//! Flatten a board into per-layer primitives, in world coordinates.

use crate::Options;
use crate::gbr::{Ap, Attr, Prim};
use coppercraft_geom::{Coord, Point, Polygon, pt};
use coppercraft_model::expansion::Expansions;
use coppercraft_model::flip::Flip;
use coppercraft_model::outline::oriented_box;
use coppercraft_model::pcb::*;
use coppercraft_shapes::{Copper, Corners, Drill, Place, Removed, Shape, corner_radius, font, octagon, rounded_rect, slot_length, span_name};

pub struct Collected {
    /// Copper primitives with their X2 attributes (aperture function, net, pad, component).
    pub copper: Vec<Vec<(Prim, Attr)>>,
    pub silk: [Vec<Prim>; 2],
    pub mask: [Vec<Prim>; 2],
    /// What drew each primitive of `silk` and of `mask`.
    pub silk_by: [Vec<By>; 2],
    pub mask_by: [Vec<By>; 2],
    pub paste: [Vec<Prim>; 2],
    pub edge: Vec<Prim>,
    /// Mechanical layers by number (Mechanical 10, the outline marks, goes in `edge` instead).
    pub mech: std::collections::BTreeMap<u8, Vec<Prim>>,
    /// Mechanical layers holding board objects, not only what component footprints draw.
    pub free_mech: std::collections::BTreeSet<u8>,
    pub drills: Vec<Drill>,
}

/// The object a primitive was drawn by: its item, and the index of its part.
#[derive(Clone, Copy)]
pub struct By {
    pub part: Option<usize>,
    pub item: coppercraft_model::Id,
    pub kind: Opener,
}

/// The kinds of object that open the solder mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Opener {
    Pad,
    Via,
    /// Drawn on the solder mask layer.
    Drawn,
}

impl Collected {
    /// The primitives added since the last call were drawn by `item`.
    fn drawn_by(&mut self, item: &Item, part: Option<usize>) {
        let kind = match &item.kind {
            Kind::Pad(p) if matches!(p.layer, Layer::Copper(_) | Layer::Plane(_) | Layer::MultiLayer) => Opener::Pad,
            Kind::Via(_) => Opener::Via,
            _ => Opener::Drawn,
        };
        let by = By { part, item: item.id, kind };
        for (prims, bys) in [(&self.silk, &mut self.silk_by), (&self.mask, &mut self.mask_by)] {
            prims.iter().zip(bys).for_each(|(p, b)| b.resize(p.len(), by));
        }
    }

    /// Move everything by `d` (to write coordinates from the user origin).
    pub fn shift(&mut self, d: Point) {
        let mv = |p: &mut Point| *p = pt(p.x + d.x, p.y + d.y);
        let prim = |p: &mut Prim| match p {
            Prim::Flash(a, _) => mv(a),
            Prim::Draw(a, b, _) => {
                mv(a);
                mv(b);
            }
            Prim::Arc(a, _) => mv(&mut a.centre),
            Prim::Region(g) => g.outline.iter_mut().chain(g.holes.iter_mut().flatten()).for_each(mv),
        };
        self.copper.iter_mut().flatten().for_each(|(p, _)| prim(p));
        let plain = self.silk.iter_mut().chain(&mut self.mask).chain(&mut self.paste).chain(std::iter::once(&mut self.edge)).chain(self.mech.values_mut());
        plain.flatten().for_each(prim);
        for h in &mut self.drills {
            mv(&mut h.at);
            if let Some((a, b)) = &mut h.slot {
                mv(a);
                mv(b);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Target {
    Cu(usize),
    Silk(usize),
    Mask(usize),
    Paste(usize),
    /// The profile (Edge_Cuts) Gerber: [`Layer::OUTLINE_MARKS`].
    Edge,
    /// A mechanical layer's own Gerber.
    Mech(u8),
}

struct Ctx<'a> {
    copper: Copper,
    flip: Flip,
    profile_width: Coord,
    /// The mask and paste growth of the pad or via being collected: its own, else its rule's, else the
    /// options'.
    mask_exp: Coord,
    paste_exp: Coord,
    /// Sides the mask covers the pad or via on, as its footprint sees them.
    tented: Sides,
    out: Collected,
    /// Net and component of the item being collected, for copper attributes.
    net: Option<String>,
    comp: Option<String>,
    /// Inner layers the current via or pad has no shape on (Remove Unused Pad Shapes).
    bare: &'a [Layer],
}

/// The copper positions (0 is the top) a via, as placed on the board, is drilled between when it
/// does not go right through: a blind or buried via.
pub fn via_span(board: &Board, v: &Via) -> Option<(u8, u8)> {
    Copper::of(board).blind(v, Place::FREE)
}

/// Refuse a via, free or in a footprint, that starts or ends on a layer the stack does not have:
/// it cannot be drilled as drawn.
pub fn check_vias(board: &Board) -> Result<(), String> {
    let copper = Copper::of(board);
    let name = |l: Layer| match l {
        Layer::Copper(i) => format!("copper layer {}", u16::from(i) + 1),
        l => l.word(),
    };
    let mut bad = vec![];
    let mut note = |v: &Via, at: Point, owner: &str| {
        if copper.via(v, Place::FREE).is_none() {
            bad.push(format!("the via at ({:.3}, {:.3}) mm{owner} from {} to {}", at.x as f64 / 1e6, at.y as f64 / 1e6, name(v.from), name(v.to)));
        }
    };
    for it in &board.items {
        if let Kind::Via(v) = &it.kind {
            note(v, v.at, "");
        }
    }
    for c in &board.components {
        let place = Place::of(c);
        for it in &c.footprint.items {
            if let Kind::Via(v) = &it.kind {
                note(v, place.p(v.at), &format!(" (in {}'s footprint)", c.designator));
            }
        }
    }
    if bad.is_empty() {
        return Ok(());
    }
    let more = if bad.len() > 5 { format!("; and {} more", bad.len() - 5) } else { String::new() };
    bad.truncate(5);
    Err(format!("vias use copper layers that this {}-layer stack does not have: {}{more}. Delete or replace them (or the footprint holding them), or give the board those layers again with pcb.stackup", copper.count(), bad.join("; ")))
}

/// What to tell the user when fab files have blind or buried drill files: how many vias, between
/// which layers, and which parts' footprints hold some.
pub fn blind_warning(board: &Board) -> Option<String> {
    let copper = Copper::of(board);
    let (mut n, mut pairs, mut parts) = (0, std::collections::BTreeSet::new(), Vec::<&str>::new());
    let mut note = |k: &Kind, place: Place| {
        let Kind::Via(v) = k else { return false };
        let Some(s) = copper.blind(v, place) else { return false };
        n += 1;
        pairs.insert(s);
        true
    };
    for it in &board.items {
        note(&it.kind, Place::FREE);
    }
    for c in &board.components {
        // Every one is counted, so no `any`, which stops at the first.
        if c.footprint.items.iter().filter(|it| note(&it.kind, Place::of(c))).count() > 0 {
            parts.push(&c.designator);
        }
    }
    if n == 0 {
        return None;
    }
    let pairs = pairs.into_iter().map(span_name).collect::<Vec<_>>().join(", ");
    let more = if parts.len() > 10 { format!(" and {} more", parts.len() - 10) } else { String::new() };
    parts.truncate(10);
    let held = if parts.is_empty() { String::new() } else { format!(", some in the footprints of {}{more}", parts.join(", ")) };
    // Such a board has them with the board's layers, not the footprint's.
    let old = (1..VIA_REV).contains(&board.imported) && board.components.iter().any(|c| c.bottom() && c.footprint.items.iter().any(|i| matches!(&i.kind, Kind::Via(v) if copper.blind(v, Place::of(c)).is_some())));
    let old = if old { ". This board was imported from Altium by an older CopperCraft, which read those in bottom-side parts from the wrong side: import it again before making fab files" } else { "" };
    Some(format!("blind or buried vias: {n} ({pairs}){held}. They are drilled from their own files: check they are meant to be blind and that the fab offers them{old}"))
}

/// What is drawn as copper on each internal plane from Altium, which images a plane in negative and
/// so cuts it away there: the import makes free lines, fills and regions voids, but not text, what
/// footprints hold, or anything added since.
fn plane_warnings(board: &Board) -> Vec<String> {
    let copper = Copper::of(board);
    // The position of the plane an object lands on.
    let on = |it: &Item, place: Place| {
        let layer = match &it.kind {
            Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } | Kind::Region { layer, kind: RegionKind::Copper | RegionKind::Teardrop, .. } => *layer,
            Kind::Text(t) => t.layer,
            Kind::Dimension(d) => d.layer,
            _ => return None,
        };
        let p = copper.flip(copper.pos(layer)?, place.mirror());
        matches!(copper.0[p], Layer::Plane(_)).then_some(p)
    };
    let mut planes = std::collections::BTreeMap::<usize, (usize, Vec<String>)>::new();
    for it in &board.items {
        let Some(p) = on(it, Place::FREE) else { continue };
        let (what, at) = match &it.kind {
            Kind::Text(t) => (format!("text \"{}\"", t.text), t.at),
            Kind::Track { a, .. } => ("a track".into(), *a),
            Kind::Arc { arc, .. } => ("an arc".into(), arc.centre),
            Kind::Fill { a, .. } => ("a fill".into(), *a),
            Kind::Region { polygon, .. } => ("a region".into(), polygon.bbox().centre()),
            Kind::Dimension(d) => ("a dimension".into(), d.bbox().centre()),
            _ => continue,
        };
        let e = planes.entry(p).or_default();
        e.0 += 1;
        e.1.push(format!("{what} at ({:.3}, {:.3}) mm", at.x as f64 / 1e6, at.y as f64 / 1e6));
    }
    for c in &board.components {
        let mut held = std::collections::BTreeMap::<usize, usize>::new();
        c.footprint.items.iter().filter_map(|it| on(it, Place::of(c))).for_each(|p| *held.entry(p).or_default() += 1);
        for (p, n) in held {
            let e = planes.entry(p).or_default();
            e.0 += n;
            e.1.push(format!("{n} in {}'s footprint", c.designator));
        }
    }
    let said = |(p, (n, mut what)): (usize, (usize, Vec<String>))| {
        let name = board.stack.layers.iter().find(|l| l.layer == Some(copper.0[p])).map_or("?", |l| l.name.as_str());
        let more = if what.len() > 5 { format!("; and {} more", what.len() - 5) } else { String::new() };
        what.truncate(5);
        format!("internal plane {name} has {n} object(s) drawn on it: {}{more}. These files have them as copper, but Altium cuts them out of the plane. Move them to another layer, or, where the plane should be cut, draw a pour cutout there instead (pcb.place.region with \"kind\": \"pour_cutout\") and delete them", what.join("; "))
    };
    planes.into_iter().map(said).collect()
}

/// Text of the board itself that these files show as typed, though it names a value as Altium does
/// (`.Name`): the project has none, or it changes with the day or the layer. `board` is as it is made
/// ([`coppercraft_model::panel::flatten`]), so the names that have a value are filled in.
fn unfilled_text(board: &Board) -> std::collections::BTreeSet<String> {
    let texts = board.items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some(t) } else { None });
    texts.flat_map(|t| coppercraft_model::part_text::dot_names(&t.text).map(move |name| {
        let on = match t.layer {
            Layer::TopOverlay => "the top silkscreen".into(),
            Layer::BottomOverlay => "the bottom silkscreen".into(),
            Layer::Mechanical(n) => format!("mechanical layer {n}"),
            l => format!("layer {l:?}"),
        };
        let fix = if coppercraft_model::part_text::per_plot(name) {
            format!("`.{name}` depends on the day or the layer plotted, and is not filled in here: write the words themselves (pcb.set_text)")
        } else if t.text_box.is_none() && t.text.split_whitespace().count() > 1 {
            format!("as in Altium, `.{name}` is filled in among other words only in a text with a box: place it as a text of its own, or write the words themselves (pcb.set_text)")
        } else {
            format!("the project has no value for `.{name}`: add a project parameter `{name}` (sch.sheet.template.apply `params`), or write the words themselves (pcb.set_text)")
        };
        format!("the text {:?} on {on} is made as it is typed: {fix}", t.text)
    })).collect()
}

/// What an older import read wrongly, for `board` and each board on the flattened panel it is:
/// keepouts as copper, bare vias and copper as covered by mask, inner copper, and text and part
/// graphics on an internal plane.
pub fn import_warnings(board: &Board) -> Vec<String> {
    let said = |who: &str, rev: u32, old_plane_art: bool| {
        let read = [
            ((1..KEEPOUT_REV).contains(&rev), "read keepouts on copper layers as copper, so the fab files may have copper where the design keeps it out"),
            ((1..MASK_REV).contains(&rev), "did not read where Altium leaves vias and copper bare of solder mask, so the solder mask files cover them"),
            // Older boards are told to import again by the two above.
            ((MASK_REV..PADS_REV).contains(&rev), "could read the copper of pads, internal planes and polygons wrongly, mostly on inner layers"),
            ((1..PLANE_VOID_REV).contains(&rev) && old_plane_art, "read the text and the graphics of parts drawn on an internal plane as copper, so the fab files may have copper where Altium cuts the plane away"),
        ];
        read.into_iter().filter(|r| r.0).map(|(_, what)| format!("{who} was imported from Altium by an older CopperCraft, which {what}: import it again before making fab files")).collect::<Vec<_>>()
    };
    let on_panel = board.copied.boards.iter().flat_map(|(name, rev)| said(&format!("board `{name}`"), *rev, board.copied.old_plane_art.contains(name)));
    said("this board", board.imported, board.plane_art_as_copper()).into_iter().chain(on_panel).collect()
}

/// What to know before sending `board`'s files to a fab: its blind and buried vias, copper drawn on
/// internal planes, what an older import read wrongly ([`import_warnings`]), text with no value, and
/// what the import could not hold.
pub fn fab_warnings(board: &Board) -> Vec<String> {
    blind_warning(board).into_iter().chain(plane_warnings(board)).chain(import_warnings(board)).chain(unfilled_text(board)).chain(board.not_held.iter().cloned()).collect()
}

pub fn collect(board: &Board, opts: &Options) -> Collected {
    let copper = Copper::of(board);
    let expansions = Expansions::of(board);
    let n = copper.count();
    let removed = Removed::of(board);
    let mut cx = Ctx {
        copper,
        flip: board.flip(),
        profile_width: opts.profile_width,
        mask_exp: opts.mask_expansion,
        paste_exp: opts.paste_expansion,
        tented: Sides::default(),
        out: Collected { copper: vec![vec![]; n], silk: Default::default(), mask: Default::default(), silk_by: Default::default(), mask_by: Default::default(), paste: Default::default(), edge: vec![], mech: Default::default(), free_mech: Default::default(), drills: coppercraft_shapes::drills(board) },
        net: None,
        comp: None,
        bare: &[],
    };
    let net_name = |i: &Item| {
        let id = match &i.kind {
            Kind::Pad(p) => p.net.or(i.net),
            Kind::Pour(p) => p.net.or(i.net),
            _ => i.net,
        };
        id.and_then(|n| board.net_name(n)).map(str::to_string)
    };
    for item in &board.items {
        cx.net = net_name(item);
        cx.bare = removed.item(item.id);
        cx.expand(opts, expansions.of_item(item, None));
        cx.item(item, Place::FREE);
        cx.out.drawn_by(item, None);
    }
    for (k, comp) in board.components.iter().enumerate() {
        cx.comp = Some(comp.designator.clone());
        for item in &comp.footprint.items {
            cx.net = net_name(item);
            cx.bare = match &item.kind {
                Kind::Pad(p) => removed.pad(item.id, Some(comp.id), &p.name),
                Kind::Via(_) => removed.item(item.id),
                _ => &[],
            };
            cx.expand(opts, expansions.of_item(item, Some(comp)));
            cx.item(item, Place::of(comp));
            cx.out.drawn_by(item, Some(k));
        }
    }
    // Fab drawing tables, counting the same drills.
    (cx.net, cx.comp, cx.bare) = (None, None, &[]);
    cx.expand(opts, Expansion::default());
    for kind in coppercraft_shapes::table::board_kinds(board) {
        let item = Item { id: Default::default(), origin: None, net: None, kind };
        cx.item(&item, Place::FREE);
        cx.out.drawn_by(&item, None);
    }
    let w = opts.profile_width;
    for e in board.outline.iter().chain(board.cutouts.iter().flatten()) {
        cx.out.edge.push(match e {
            Edge::Line { a, b } => Prim::Draw(*a, *b, w),
            Edge::Arc { arc } => Prim::Arc(*arc, w),
        });
    }
    cx.out
}

/// Copper shape of a pad grown by `grow` on every side.
pub fn pad_prims(at: Point, angle: f64, shape: PadShape, size: Point, grow: Coord) -> Vec<Prim> {
    if size.x <= 0 || size.y <= 0 {
        return vec![];
    }
    let (mut w, mut h) = (size.x + 2 * grow, size.y + 2 * grow);
    if w <= 0 || h <= 0 {
        return vec![];
    }
    let a = angle.rem_euclid(360.0);
    let q = a % 90.0;
    let axis = q < 1e-6 || 90.0 - q < 1e-6;
    if axis && ((a / 90.0).round() as i64) % 2 == 1 {
        std::mem::swap(&mut w, &mut h);
    }
    let a = if axis { 0.0 } else { a };
    let round_like = |w: Coord, h: Coord| -> Vec<Prim> {
        if w == h {
            vec![Prim::Flash(at, Ap::C(w))]
        } else if axis {
            vec![Prim::Flash(at, Ap::O(w, h))]
        } else {
            let (long, short) = (w.max(h), w.min(h));
            let half = pt((long - short) / 2, 0);
            let half = if w >= h { half } else { pt(0, (long - short) / 2) };
            vec![Prim::Draw(at - half.rotated(a), at + half.rotated(a), short)]
        }
    };
    let region = |ring: Vec<Point>| vec![Prim::Region(Polygon::new(ring))];
    match shape {
        PadShape::Round => round_like(w, h),
        PadShape::Rect => {
            if axis { vec![Prim::Flash(at, Ap::R(w, h))] } else { region(oriented_box(at, w, h, a)) }
        }
        PadShape::Octagon => region(octagon(at, w, h, a)),
        PadShape::RoundRect(pct) => {
            let r0 = corner_radius(size, pct) + grow;
            if r0 <= 0 {
                return pad_prims(at, angle, PadShape::Rect, size, grow);
            }
            if 2 * r0 >= w.min(h) {
                return round_like(w, h);
            }
            if axis { vec![Prim::Flash(at, Ap::RoundRect(w, h, r0))] } else { region(rounded_rect(at, w, h, r0, a, Corners::Inside(8))) }
        }
    }
}

impl Ctx<'_> {
    fn targets(&self, l: Layer, mirror: bool) -> Vec<Target> {
        let s = usize::from(mirror);
        let flip = |side: usize| side ^ s;
        match l {
            Layer::Copper(_) | Layer::Plane(_) | Layer::MultiLayer => self.copper.targets(l, mirror).into_iter().map(Target::Cu).collect(),
            Layer::TopOverlay => vec![Target::Silk(flip(0))],
            Layer::BottomOverlay => vec![Target::Silk(flip(1))],
            Layer::TopSolder => vec![Target::Mask(flip(0))],
            Layer::BottomSolder => vec![Target::Mask(flip(1))],
            Layer::TopPaste => vec![Target::Paste(flip(0))],
            Layer::BottomPaste => vec![Target::Paste(flip(1))],
            l if l == Layer::OUTLINE_MARKS => vec![Target::Edge],
            // A bottom-side part's courtyard is on the paired layer.
            l => match if mirror { self.flip.paired(l) } else { l } {
                Layer::Mechanical(n) => vec![Target::Mech(n)],
                _ => vec![],
            },
        }
    }

    /// Copper attributes for the current item with aperture function `func`.
    fn attr(&self, func: &'static str, pad: Option<&str>) -> Attr {
        Attr { func: Some(func), net: self.net.clone(), pad: pad.zip(self.comp.as_deref()).map(|(p, c)| (c.to_string(), p.to_string())), comp: self.comp.clone() }
    }

    fn bucket(&mut self, t: Target) -> &mut Vec<Prim> {
        match t {
            Target::Cu(_) => unreachable!("copper goes through put_cu"),
            Target::Silk(s) => &mut self.out.silk[s],
            Target::Mask(s) => &mut self.out.mask[s],
            Target::Paste(s) => &mut self.out.paste[s],
            Target::Edge => &mut self.out.edge,
            Target::Mech(n) => self.out.mech.entry(n).or_default(),
        }
    }

    fn put(&mut self, layer: Layer, xf: Place, prim: &Prim) {
        self.put_as(layer, xf, prim, "Conductor");
    }

    /// Like [`Ctx::put`], with the aperture function copper gets.
    fn put_as(&mut self, layer: Layer, xf: Place, prim: &Prim, func: &'static str) {
        for t in self.targets(layer, xf.mirror()) {
            match t {
                Target::Cu(i) => {
                    let a = self.attr(func, None);
                    self.out.copper[i].push((prim.clone(), a));
                }
                t => {
                    if let (Target::Mech(n), None) = (&t, xf.0) {
                        self.out.free_mech.insert(*n);
                    }
                    self.bucket(t).push(prim.clone());
                }
            }
        }
    }

    fn item(&mut self, item: &Item, xf: Place) {
        match &item.kind {
            Kind::Via(v) => self.via(v, xf),
            Kind::Pad(p) => self.pad(p, xf),
            Kind::Region { polygon, kind: RegionKind::BoardCutout, .. } => {
                let o = xf.ring(&polygon.outline);
                self.out.edge.extend((0..o.len()).map(|i| Prim::Draw(o[i], o[(i + 1) % o.len()], self.profile_width)));
            }
            Kind::Region { kind: RegionKind::Cutout | RegionKind::KeepOut, .. } => {}
            Kind::Track { .. } | Kind::Arc { .. } | Kind::Fill { .. } | Kind::Region { .. } => {
                if let Some((layer, shape)) = Shape::of(&item.kind, xf) {
                    self.put(layer, xf, &match shape {
                        Shape::Line(a, b, width) => Prim::Draw(a, b, width),
                        Shape::Arc(arc, width) => Prim::Arc(arc, width),
                        Shape::Area(g) => Prim::Region(g),
                    });
                }
            }
            Kind::Text(t) => self.text(t, xf),
            Kind::Pour(p) => {
                for g in &p.fill {
                    self.put(p.layer, xf, &Prim::Region(xf.polygon(g)));
                }
            }
            // A dimension plots the lines, arcs and text it draws.
            Kind::Dimension(d) => {
                let d = xf.0.map_or_else(|| d.clone(), |pl| d.placed(&pl, self.flip));
                let free = self.out.free_mech.clone();
                for kind in d.shapes() {
                    self.item(&Item { id: item.id, origin: None, net: None, kind }, Place::FREE);
                }
                if xf.0.is_some() {
                    self.out.free_mech = free;
                }
            }
        }
    }

    /// Stroke text plots as stroke-font segments (see [`font::board_text`]), so silk designators
    /// read like the board view shows them; TrueType text as its filled outlines.
    fn text(&mut self, t: &Text, xf: Place) {
        let placed = xf.text(t);
        let func = if self.net.is_some() { "Conductor" } else { "NonConductor" };
        if !placed.font.is_stroke() {
            // TrueType text plots as filled regions, holes joined by cut-ins.
            for g in font::board_outline(&placed) {
                self.put_as(t.layer, xf, &Prim::Region(g), func);
            }
            return;
        }
        for (a, b) in font::board_text(&placed) {
            self.put_as(t.layer, xf, &Prim::Draw(a, b, t.stroke), func);
        }
    }

    fn expand(&mut self, opts: &Options, e: Expansion) {
        (self.mask_exp, self.paste_exp, self.tented) = (e.mask.unwrap_or(opts.mask_expansion), e.paste.unwrap_or(opts.paste_expansion), e.tented);
    }

    fn via(&mut self, v: &Via, xf: Place) {
        let Some((a, b)) = self.copper.via(v, xf) else { return };
        for p in a..=b {
            if self.unused(p) {
                continue;
            }
            let attr = self.attr("ViaPad", None);
            self.out.copper[p].push((Prim::Flash(xf.p(v.at), Ap::C(v.diameter)), attr));
            if let Some(side) = self.copper.side(p).filter(|&s| !self.tented.on(s, xf.mirror())) {
                self.out.mask[side].extend(pad_prims(xf.p(v.at), 0.0, PadShape::Round, pt(v.diameter, v.diameter), self.mask_exp));
            }
        }
    }

    /// The current via has no shape on this inner layer. An internal plane has no pads at
    /// all: its fill reaches the hole or keeps clear of it.
    fn unused(&self, pos: usize) -> bool {
        self.copper.side(pos).is_none() && self.bare.contains(&self.copper.0[pos]) || matches!(self.copper.0[pos], Layer::Plane(_))
    }

    fn pad(&mut self, pad: &Pad, xf: Place) {
        let at = xf.p(pad.at);
        let angle = xf.angle(pad.angle);
        // A pad on a paste, mask, overlay or mechanical layer is a shape drawn there, as it is.
        if !matches!(pad.layer, Layer::Copper(_) | Layer::Plane(_) | Layer::MultiLayer) {
            for prim in pad_prims(at, angle, pad.shape, pad.size, 0) {
                self.put(pad.layer, xf, &prim);
            }
            return;
        }
        let func = match (&pad.hole, &self.comp) {
            // A panel's fiducial (a free pad called Fiducial).
            (None, None) if pad.name == "Fiducial" => "FiducialPad,Global",
            (None, _) => "SMDPad,CuDef",
            (Some(h), _) if !h.plated => "WasherPad",
            (Some(_), Some(_)) => "ComponentPad",
            (Some(_), None) => "WasherPad",
        };
        let attr = self.attr(func, Some(&pad.name));
        for on in self.copper.pad(pad, xf).filter(|on| on.here) {
            let copper = self.copper.has_pad(pad, &on, self.bare);
            if copper {
                self.out.copper[on.at].extend(pad_prims(at, angle, on.shape, on.size, 0).into_iter().map(|q| (q, attr.clone())));
            }
            if let Some(side) = self.copper.side(on.at) {
                // A hole with no pad has only a mask opening, and a bare slot's covers the whole slot.
                let open = pad.hole.as_ref().filter(|_| !copper).map_or(on.size, |h| pt(on.size.x.max(slot_length(h)), on.size.y.max(h.diameter)));
                if !self.tented.on(side, xf.mirror()) {
                    self.out.mask[side].extend(pad_prims(at, angle, on.shape, open, self.mask_exp));
                }
                // A paste expansion that shrinks the pad to nothing (fiducials) means no stencil opening.
                let no_paste = 2 * self.paste_exp <= -on.size.x.min(on.size.y);
                if pad.hole.is_none() && !no_paste {
                    let pp = pad_prims(at, angle, on.shape, on.size, self.paste_exp);
                    self.out.paste[side].extend(pp);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_geom::mm;
    use coppercraft_model::Id;

    #[test]
    fn a_board_cutout_uses_the_profile_line_width() {
        let ring = vec![pt(0, 0), pt(mm(2.0), 0), pt(mm(2.0), mm(2.0)), pt(0, mm(2.0))];
        let cutout = Item { id: Id(1), origin: None, net: None, kind: Kind::Region { layer: Layer::MultiLayer, polygon: Polygon::new(ring), kind: RegionKind::BoardCutout } };
        let board = Board { name: "c".into(), items: vec![cutout.into()], ..Default::default() };
        let width = mm(0.2);
        let c = collect(&board, &Options { profile_width: width, ..Options::default() });
        assert!(!c.edge.is_empty(), "the cutout is plotted");
        assert!(c.edge.iter().all(|p| matches!(p, Prim::Draw(_, _, w) if *w == width)), "{:?}", c.edge);
    }
}
