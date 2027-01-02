//! Panels: a board whose [`EmbeddedBoard`] arrays place copies of other boards of the project.
//! [`flatten`] stamps each copy into one plain board so every output (Gerbers, drill, BOM, PnP,
//! drawings) and check sees the whole panel. Copies keep their net names and get designators
//! suffixed by copy number (`R1_1`, `R1_2`...), counted row by row from the bottom-left, and so
//! do their nets (`GND_1`). Their board's classes, pairs and rule scopes still mean them.

use crate::classes::pad_part;
use crate::pairs::scoped_pairs;
use crate::pcb::{Board, ComponentClass, DiffPair, Edge, EmbeddedBoard, Item, KeepOutKinds, KeepOutOwner, Kind, NetClass, NetId, PadClass, PairClass, PolygonClass, Stripped};
use crate::frame::Fields;
use crate::{Id, Origin, PartRef, Project};
use coppercraft_geom::{Arc, Placement, Point, Polygon, Rect, pt};
use std::collections::HashMap;

/// What `pcb.panel.auto` made carries this origin (with the preset's name), so running it again
/// replaces exactly those objects and leaves what was added by hand.
pub const AUTO: &str = "pcb.panel.auto";

/// Whether `pcb.panel.auto` made this item.
pub fn is_auto(i: &Item) -> bool {
    i.origin.as_ref().is_some_and(|o| o.file == AUTO)
}

/// Where text on a panel strip is anchored along it: its values change length, and it keeps this
/// point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Along {
    Left,
    #[default]
    Centre,
    Right,
}

impl Along {
    /// How much of the text lies before its anchor.
    pub fn before(self) -> f64 {
        match self {
            Along::Left => 0.0,
            Along::Centre => 0.5,
            Along::Right => 1.0,
        }
    }
}

/// The origin of the text on the top or bottom strip of a panel laid out by preset `preset`.
pub fn strip_origin(preset: &str, top: bool, along: Along) -> Origin {
    Origin { file: AUTO.into(), stream: preset.into(), index: 1 + along as u32 + if top { 3 } else { 0 } }
}

/// The strip a panel's strip text is on (true for the top one) and how it is anchored; none for
/// anything else.
pub fn strip_text(i: &Item) -> Option<(bool, Along)> {
    let n = i.origin.as_ref().filter(|o| o.file == AUTO && matches!(i.kind, Kind::Text(_)))?.index.checked_sub(1)?;
    Some((n >= 3, *[Along::Left, Along::Centre, Along::Right].get(n as usize % 3)?)).filter(|_| n < 6)
}

/// Whether this primitive is text that shows a value or keeps an anchor other than its start.
/// Text of the board itself also shows parameters as Altium does (`dots`, `.Name`); a part's shows
/// its part's ([`crate::part_text::special`]).
fn has_values(i: &Item, dots: bool) -> bool {
    matches!(&i.kind, Kind::Text(t) if t.text.contains('{') || dots && crate::part_text::dot_names(&t.text).next().is_some()) || strip_text(i).is_some()
}

/// Whether text on `b` shows a value (`{Rev}`), so what it says can change with the project.
pub fn shows_values(b: &Board) -> bool {
    shows(b, true)
}

fn shows(b: &Board, dots: bool) -> bool {
    b.items.iter().any(|i| has_values(i, dots)) || b.components.iter().any(|c| c.footprint.items.iter().any(|i| has_values(i, false)))
}

/// Primitive `i` with its values filled in from `f`.
fn fill_item(i: &mut Item, f: &Fields, dots: bool) {
    let along = strip_text(i).map(|x| x.1);
    if let Kind::Text(t) = &mut i.kind {
        if dots {
            t.text = f.fill_dots(&t.text, t.text_box.is_some());
        }
        *t = f.board_text(t, along.unwrap_or(Along::Left).before());
    }
    // It starts where it is drawn now.
    if let Some(o) = i.origin.as_mut().filter(|_| along.is_some()) {
        o.index = 0;
    }
}

fn fill_values(b: &mut Board, f: &Fields, dots: bool) {
    for i in b.items.iter_mut().filter(|i| has_values(i, dots)) {
        fill_item(i, f, dots);
    }
    for c in b.components.iter_mut().filter(|c| c.footprint.items.iter().any(|i| has_values(i, false))) {
        c.footprint.items.iter_mut().filter(|i| has_values(i, false)).for_each(|i| fill_item(i, f, false));
    }
}

/// Board `bi` with the values in its own text filled in, its arrays left as they are; none when no
/// text shows a value.
pub fn own_text(project: &Project, bi: usize) -> Option<Board> {
    own(project, bi, true)
}

fn own(project: &Project, bi: usize, dots: bool) -> Option<Board> {
    let b = project.boards.get(bi).filter(|b| shows(b, dots))?;
    let mut b = (**b).clone();
    fill_values(&mut b, &Fields::of_board(project, bi), dots);
    Some(b)
}

/// `item` of board `bi` with the values in its text filled in; none when it shows none.
pub fn own_words(project: &Project, bi: usize, item: &Item) -> Option<Kind> {
    let mut i = Some(item).filter(|i| has_values(i, true))?.clone();
    fill_item(&mut i, &Fields::of_board(project, bi), true);
    Some(i.kind)
}

/// The project with the values in every board's text filled in, for files that hold panels as they
/// are (KiCad, Altium). Altium fills in its own `.Name`s, so for it they stay as typed (`dots` false).
pub fn with_text(project: &Project, dots: bool) -> std::borrow::Cow<'_, Project> {
    let filled: Vec<(usize, Board)> = (0..project.boards.len()).filter_map(|i| Some((i, own(project, i, dots)?))).collect();
    if filled.is_empty() {
        return std::borrow::Cow::Borrowed(project);
    }
    let mut p = project.clone();
    for (i, b) in filled {
        p.boards[i] = b.into();
    }
    std::borrow::Cow::Owned(p)
}

/// The board's outline extent (empty when it has none).
pub fn outline_box(board: &Board) -> Rect {
    let mut r = Rect::EMPTY;
    for e in &board.outline {
        match e {
            Edge::Line { a, b } => {
                r.add(*a);
                r.add(*b);
            }
            Edge::Arc { arc } => r = r.union(arc.bbox()),
        }
    }
    r
}

/// The child board an array places: matched by file name or board name, case ignored.
pub fn child<'a>(project: &'a Project, a: &EmbeddedBoard) -> Result<(usize, &'a Board), String> {
    let k = a.child.trim();
    let stem = |s: &str| s.rsplit_once('.').map_or(s, |x| x.0).to_ascii_lowercase();
    project
        .boards
        .iter()
        .enumerate()
        .find(|(_, b)| b.file.eq_ignore_ascii_case(k) || b.name.eq_ignore_ascii_case(k) || stem(&b.file) == stem(k))
        .map(|(i, b)| (i, &**b))
        .ok_or_else(|| {
            let names: Vec<String> = project.boards.iter().map(|b| format!("\"{}\"", b.file)).collect();
            format!("embedded board `{k}` is not a board of this project (it has {})", names.join(", "))
        })
}

/// Where each copy of the array goes: its placement on the panel, row by row from the bottom-left.
pub fn copies(a: &EmbeddedBoard) -> Vec<Placement> {
    let mut v = vec![];
    for r in 0..a.rows {
        for c in 0..a.cols {
            let at = a.at + pt(a.spacing.x * c as i64, a.spacing.y * r as i64);
            v.push(Placement { at, rotation: a.rotation, mirror: a.mirror });
        }
    }
    v
}

/// A chain of board edges as the points of its ring.
pub fn ring(edges: &[Edge]) -> Vec<Point> {
    let mut pts = vec![];
    for e in edges {
        match e {
            Edge::Line { a, b } => pts.extend([*a, *b]),
            Edge::Arc { arc } => pts.extend(arc.flatten(25_400)),
        }
    }
    pts.dedup();
    while pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    pts
}

/// The outline of every copy of an array on its panel, in the order of [`copies`]. Empty when its
/// board is not in the project or has no outline.
pub fn outlines(project: &Project, a: &EmbeddedBoard) -> Vec<Vec<Point>> {
    let one = child(project, a).map(|(_, b)| ring(&b.outline)).unwrap_or_default();
    if one.len() < 3 { vec![] } else { copies(a).iter().map(|xf| one.iter().map(|q| xf.apply(*q)).collect()).collect() }
}

/// The box round every copy of an array (its first copy's origin when it has no outline to show).
pub fn array_box(project: &Project, a: &EmbeddedBoard) -> Rect {
    let r: Rect = outlines(project, a).into_iter().flatten().collect();
    if r.is_empty() { Rect::new(a.at, a.at) } else { r }
}

/// Move and turn an array as one object: `f` maps the panel's points and `turn` is its rotation in
/// degrees. The copies stand on an upright grid, so more than one turns by quarter turns only.
pub fn transform_array(a: &mut EmbeddedBoard, f: &dyn Fn(Point) -> Point, turn: f64) -> Result<(), String> {
    let turn = turn.rem_euclid(360.0);
    let quarters = (turn / 90.0).round();
    if a.rows * a.cols > 1 && turn != 0.0 && (turn - quarters * 90.0).abs() > 1e-9 {
        return Err(format!("the array of {} ({} x {}) turns by 90, 180 or 270 degrees only: use one of those, or place one copy (rows 1, cols 1) to turn it by {turn} degrees", a.child, a.rows, a.cols));
    }
    a.at = f(a.at);
    if a.rows * a.cols > 1 && turn != 0.0 {
        for _ in 0..quarters as u32 % 4 {
            (a.rows, a.cols, a.spacing) = (a.cols, a.rows, pt(-a.spacing.y, a.spacing.x));
        }
        // The first copy is the bottom-left one again.
        if a.spacing.x < 0 {
            (a.at.x, a.spacing.x) = (a.at.x + a.spacing.x * (i64::from(a.cols) - 1), -a.spacing.x);
        }
        if a.spacing.y < 0 {
            (a.at.y, a.spacing.y) = (a.at.y + a.spacing.y * (i64::from(a.rows) - 1), -a.spacing.y);
        }
    }
    a.rotation = (a.rotation + turn).rem_euclid(360.0);
    Ok(())
}

/// Copper layers are numbered from the top, so `child` fits on `panel` only when both have as many:
/// else its inner layers land on the panel's outer ones. A board with no stack has two.
pub fn check_layers(panel: &Board, child: &Board) -> Result<(), String> {
    let count = |b: &Board| if b.stack.layers.is_empty() { 2 } else { b.stack.copper_count() };
    let (p, c) = (count(panel), count(child));
    if p == c {
        return Ok(());
    }
    Err(format!(
        "board `{}` has {c} copper layers and the panel `{}` has {p}, so its copper would land on the wrong layers: run pcb.panel.auto on the panel (Design > Panelization) to lay it out again with the board's layer stack, or give the panel {c} layers with pcb.stackup (Design > Layer Stack Manager) to keep a layout made by hand (boards with different layer counts need a panel each)",
        child.name, panel.name
    ))
}

/// `R1_3` -> `R1`: the designator a panel copy came from, if it has a copy suffix.
pub fn base_designator(d: &str) -> Option<&str> {
    let (base, n) = d.rsplit_once('_')?;
    (!base.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(base)
}

fn polygon(p: &Polygon, xf: &Placement) -> Polygon {
    Polygon { outline: p.outline.iter().map(|q| xf.apply(*q)).collect(), holes: p.holes.iter().map(|h| h.iter().map(|q| xf.apply(*q)).collect()).collect() }
}

fn arc(a: &Arc, xf: &Placement) -> Arc {
    Arc { centre: xf.apply(a.centre), start: a.start + xf.rotation, ..*a }
}

fn edge(e: &Edge, xf: &Placement) -> Edge {
    match e {
        Edge::Line { a, b } => Edge::Line { a: xf.apply(*a), b: xf.apply(*b) },
        Edge::Arc { arc: a } => Edge::Arc { arc: arc(a, xf) },
    }
}

/// The nets and parts of a flattened panel that are copies, each with its name on its own board
/// (`GND_2` is `GND`), so a rule scoped to a net or part holds on its copies. Also the boards they
/// come from.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Copied {
    pub nets: HashMap<String, String>,
    pub parts: HashMap<String, String>,
    /// Each embedded board once: its name and [`Board::imported`].
    pub boards: Vec<(String, u32)>,
}

/// Copy `n` of `child` in the panel's classes and pairs: a class of the board holds the copies of
/// what it held, beside what the panel's class of that name has. A pair keeps its name, which
/// scopes ask for.
fn classes(out: &mut Board, child: &Board, n: u32) {
    /// The class `is` finds in `list`, or a new one.
    fn class<T>(list: &mut Vec<T>, is: impl Fn(&T) -> bool, new: T) -> &mut T {
        let i = list.iter().position(is).unwrap_or(list.len());
        if i == list.len() {
            list.push(new);
        }
        &mut list[i]
    }
    let copy = |name: &String| format!("{name}_{n}");
    for c in &child.classes {
        class(&mut out.classes, |x| x.name == c.name, NetClass { name: c.name.clone(), nets: vec![] }).nets.extend(c.nets.iter().map(copy));
    }
    for c in &child.component_classes {
        let to = class(&mut out.component_classes, |x| x.name == c.name, ComponentClass { name: c.name.clone(), components: vec![] });
        to.components.extend(c.components.iter().map(copy));
    }
    for c in &child.pad_classes {
        let pads = c.pads.iter().filter_map(|m| child.components.iter().find_map(|p| Some(format!("{}_{n}-{}", p.designator, pad_part(m, &p.designator)?))));
        class(&mut out.pad_classes, |x| x.name == c.name, PadClass { name: c.name.clone(), pads: vec![] }).pads.extend(pads);
    }
    // Pours and pairs keep their names, so one entry stands for every copy.
    for c in &child.polygon_classes {
        let to = class(&mut out.polygon_classes, |x| x.name == c.name, PolygonClass { name: c.name.clone(), polygons: vec![] });
        to.polygons.extend(c.polygons.iter().filter(|m| !to.polygons.contains(m)).cloned().collect::<Vec<_>>());
    }
    for c in &child.pair_classes {
        let to = class(&mut out.pair_classes, |x| x.name == c.name, PairClass { name: c.name.clone(), pairs: vec![] });
        to.pairs.extend(c.pairs.iter().filter(|m| !to.pairs.contains(m)).cloned().collect::<Vec<_>>());
    }
    let net = |i: NetId| child.net_name(i).map(|name| format!("{name}_{n}"));
    out.pairs.extend(scoped_pairs(child).into_iter().filter_map(|p| Some(DiffPair { positive: net(p.pos)?, negative: net(p.neg)?, name: p.name })));
}

/// A board primitive moved and turned by `xf` (no mirror), its nets renamed through `net`.
fn kind(k: &Kind, xf: &Placement, net: &impl Fn(NetId) -> NetId) -> Kind {
    let mut k = k.clone();
    match &mut k {
        Kind::Track { a, b, .. } => (*a, *b) = (xf.apply(*a), xf.apply(*b)),
        Kind::Arc { arc: a, .. } => *a = arc(a, xf),
        Kind::Via(v) => v.at = xf.apply(v.at),
        Kind::Pad(p) => {
            p.at = xf.apply(p.at);
            p.angle = (p.angle + xf.rotation).rem_euclid(360.0);
            p.net = p.net.map(net);
        }
        Kind::Fill { a, b, angle, .. } => {
            let c = xf.apply(pt((a.x + b.x) / 2, (a.y + b.y) / 2));
            let h = pt((b.x - a.x).abs() / 2, (b.y - a.y).abs() / 2);
            (*a, *b) = (c - h, c + h);
            *angle = (*angle + xf.rotation).rem_euclid(360.0);
        }
        Kind::Region { polygon: p, .. } => *p = polygon(p, xf),
        Kind::Text(t) => {
            t.at = xf.apply(t.at);
            t.angle = (t.angle + xf.rotation).rem_euclid(360.0);
        }
        Kind::Pour(p) => {
            p.outline = p.outline.iter().map(|q| xf.apply(*q)).collect();
            p.fill = p.fill.iter().map(|f| polygon(f, xf)).collect();
            p.net = p.net.map(net);
        }
        Kind::Dimension(d) => d.transform(xf),
    }
    k
}

/// Footprint primitives are in the part's frame: only their nets change.
fn renet(k: &Kind, net: &impl Fn(NetId) -> NetId) -> Kind {
    let mut k = k.clone();
    match &mut k {
        Kind::Pad(p) => p.net = p.net.map(net),
        Kind::Pour(p) => p.net = p.net.map(net),
        _ => {}
    }
    k
}

/// What the import of board `bi`, or of a board it embeds, could not hold ([`Board::not_held`]), each said once.
pub fn not_held(project: &Project, bi: usize) -> Vec<String> {
    let Some(panel) = project.boards.get(bi) else { return vec![] };
    let mut out = panel.not_held.clone();
    for (_, child) in panel.arrays.iter().filter_map(|a| child(project, a).ok()) {
        for w in &child.not_held {
            if !out.contains(w) {
                out.push(w.clone());
            }
        }
    }
    out
}

/// Board `bi` with its embedded board arrays stamped in: the copies' components, primitives and
/// cutouts join the panel's own (rails, fiducials, tooling holes, breakaway features), and every
/// text with its values (`{Rev}`) filled in. A board with neither comes back unchanged. The panel's rules stay its own, so each copied pad carries
/// the mask and paste expansion its board's rules give it ([`crate::expansion::applied`]). A panel whose layer count is not its boards' is refused
/// ([`check_layers`]).
pub fn flatten(project: &Project, bi: usize) -> Result<Board, String> {
    let panel = project.boards.get(bi).map(|x| &**x).ok_or_else(|| format!("no board {bi} in the project (it has {})", project.boards.len()))?;
    let mut out = panel.clone();
    out.arrays.clear();
    out.not_held = not_held(project, bi);
    let mut next = project.next_id.max(1).max(crate::file::max_id(project) + 1);
    let mut id = || {
        next += 1;
        Id(next - 1)
    };
    let mut n = 0;
    for a in &panel.arrays {
        let (ci, child) = child(project, a)?;
        if ci == bi {
            return Err(format!("board `{}` cannot embed itself: choose another board for the array", panel.name));
        }
        if !child.arrays.is_empty() {
            return Err(format!("`{}` is itself a panel: embed the single board instead", child.name));
        }
        if a.mirror {
            return Err(format!("embedded board `{}` is mirrored, and bottom-side copies are not built yet: set mirror false", a.child));
        }
        check_layers(panel, child)?;
        let from = (child.name.clone(), child.imported);
        if !out.copied.boards.contains(&from) {
            out.copied.boards.push(from);
        }
        let child = &crate::expansion::applied(child);
        for xf in copies(a) {
            n += 1;
            // Each copy has its own nets, named like its designators (`GND_2`), so checks see
            // copies as separate circuits.
            let map: Vec<NetId> = child
                .nets
                .iter()
                .map(|nt| {
                    let name = format!("{}_{n}", nt.name);
                    out.copied.nets.insert(name.clone(), nt.name.clone());
                    out.net(&name).unwrap_or_else(|| {
                        out.nets.push(crate::pcb::Net { name });
                        NetId(out.nets.len() as u32 - 1)
                    })
                })
                .collect();
            let net = |i: NetId| map.get(i.0 as usize).copied().unwrap_or(i);
            classes(&mut out, child, n);
            for c in &child.cutouts {
                out.cutouts.push(c.iter().map(|e| edge(e, &xf)).collect());
            }
            let mut ids = std::collections::HashMap::new();
            for c in &child.components {
                let mut c = c.clone();
                let old = std::mem::replace(&mut c.id, id());
                ids.insert(old, c.id);
                let was = std::mem::take(&mut c.designator);
                let new = format!("{was}_{n}");
                out.copied.parts.insert(new.clone(), was.clone());
                c.designator = new.clone();
                c.placement.at = xf.apply(c.placement.at);
                c.placement.rotation = (c.placement.rotation + xf.rotation).rem_euclid(360.0);
                for it in &mut c.footprint.items {
                    // Its designator text follows the new designator.
                    if let Kind::Text(t) = &mut it.kind && t.text == was {
                        t.text = new.clone();
                    }
                    // A via with removed pads inside a part: its record follows it to the copy.
                    if child.stripped.iter().any(|s| s.id == it.id && s.pad.is_none()) {
                        let new = id();
                        ids.insert(it.id, new);
                        it.id = new;
                    }
                    it.kind = renet(&it.kind, &net);
                    it.net = it.net.map(net);
                }
                out.components.push(c);
            }
            for it in &child.items {
                let new = id();
                ids.insert(it.id, new);
                let kind = kind(&it.kind, &xf, &net);
                out.items.push(Item { id: new, origin: it.origin.clone(), net: it.net.map(net), kind }.into());
            }
            // Inner pads removed on the board stay removed on its copies.
            out.keepout_kinds.extend(child.keepout_kinds.iter().filter_map(|k| {
                let (id, owner) = match k.owner {
                    KeepOutOwner::Component(c) => (k.id, KeepOutOwner::Component(*ids.get(&c)?)),
                    owner => (*ids.get(&k.id)?, owner),
                };
                Some(KeepOutKinds { id, owner, kinds: k.kinds.clone() })
            }));
            out.stripped.extend(child.stripped.iter().filter_map(|s| Some(Stripped { id: *ids.get(&s.id)?, ..s.clone() })));
        }
    }
    if shows_values(&out) {
        fill_values(&mut out, &Fields::of_board(project, bi), true);
    }
    Ok(out)
}

/// Board `bi` as it is drawn and made: [`flatten`], without a copy of a board that is already so.
pub fn shown(project: &Project, bi: usize) -> Result<std::borrow::Cow<'_, Board>, String> {
    match project.boards.get(bi) {
        Some(b) if b.arrays.is_empty() && !shows_values(b) => Ok(std::borrow::Cow::Borrowed(b)),
        _ => flatten(project, bi).map(std::borrow::Cow::Owned),
    }
}

/// The project with board `bi` flattened and its text filled in, so outputs that take a project work on a panel. A copy
/// keeps its board part's key, so variants apply to it; entries for parts only on a board are
/// copied to their copies.
pub fn flatten_project(project: &Project, bi: usize) -> Result<Project, String> {
    let mut p = project.clone();
    if project.boards.get(bi).is_some_and(|b| b.arrays.is_empty() && !shows_values(b)) {
        return Ok(p);
    }
    let flat = flatten(project, bi)?;
    for v in &mut p.variants {
        let copies = |r: &PartRef| -> Vec<PartRef> {
            let PartRef::BoardPart { board_part, was } = r else { return vec![] };
            let Some(d) = project.boards.iter().flat_map(|b| &b.components).find(|c| c.id == *board_part).map(|c| &c.designator) else { return vec![] };
            flat.components.iter().filter(|c| base_designator(&c.designator) == Some(d)).map(|c| PartRef::BoardPart { board_part: c.id, was: was.clone() }).collect()
        };
        for list in [&mut v.not_fitted, &mut v.not_in_bom, &mut v.not_in_pos_files, &mut v.not_on_board] {
            *list = list.iter().flat_map(|r| std::iter::once(r.clone()).chain(copies(r))).collect();
        }
        v.overrides = v.overrides.iter().flat_map(|(r, q)| std::iter::once((r.clone(), q.clone())).chain(copies(r).into_iter().map(|c| (c, q.clone())))).collect();
    }
    p.boards[bi] = flat.into();
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcb::{Component, Footprint, Net, Pad, PadShape};
    use coppercraft_geom::{Point, mm};

    fn child() -> Board {
        let r = [pt(0, 0), pt(mm(10.0), 0), pt(mm(10.0), mm(5.0)), pt(0, mm(5.0))];
        let outline = (0..4).map(|i| Edge::Line { a: r[i], b: r[(i + 1) % 4] }).collect();
        let pad = Pad { name: "1".into(), at: Point::ZERO, angle: 0.0, layer: crate::pcb::Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) };
        let fp = Footprint { name: "R0603".into(), items: vec![Item { id: Id(3), origin: None, net: Some(NetId(0)), kind: Kind::Pad(pad) }], ..Default::default() };
        let r1 = Component { part: Default::default(), id: Id(2), origin: None, designator: "R1".into(), placement: coppercraft_geom::BoardPlacement { at: pt(mm(2.0), mm(1.0)), rotation: 90.0, mirror: false }, footprint: fp, params: vec![], unique_id: "u".into(), locked: false };
        Board { id: Id(1), name: "Child".into(), file: "Child.ccpcb".into(), outline, nets: vec![Net { name: "GND".into() }], components: vec![r1].into_iter().map(Into::into).collect::<Vec<_>>(), ..Default::default() }
    }

    #[test]
    fn a_2x3_array_flattens_to_six_copies() {
        let mut p = Project::new("P");
        p.boards.push(Board { not_held: vec!["U1.1".into()], imported: 9, ..child() }.into());
        let arr = EmbeddedBoard { id: Id(10), child: "child".into(), at: pt(mm(5.0), mm(5.0)), rows: 2, cols: 3, spacing: pt(mm(12.0), mm(7.0)), rotation: 0.0, mirror: false };
        p.boards.push(Board { id: Id(9), name: "Panel".into(), file: "Panel.ccpcb".into(), nets: vec![Net { name: "X".into() }], arrays: vec![arr], ..Default::default() }.into());
        p.next_id = 11;
        let f = flatten(&p, 1).unwrap();
        assert_eq!(f.components.len(), 6);
        assert!(f.arrays.is_empty());
        assert_eq!(f.not_held, ["U1.1"], "said once for all copies");
        assert_eq!((f.imported, &f.copied.boards), (0, &vec![("Child".into(), 9)]), "the panel itself is not imported");
        let last = f.components.iter().find(|c| c.designator == "R1_6").unwrap();
        assert_eq!(last.placement.at, pt(mm(2.0 + 5.0 + 24.0), mm(1.0 + 5.0 + 7.0)));
        assert_eq!(last.placement.rotation, 90.0);
        // Each copy's GND is its own net, after the panel's X.
        assert_eq!(f.net_name(NetId(6)), Some("GND_6"));
        let Kind::Pad(pad) = &last.footprint.items[0].kind else { panic!() };
        assert_eq!(pad.net, Some(NetId(6)));
        let mut ids: Vec<u64> = f.components.iter().map(|c| c.id.0).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 6);
        assert_eq!(base_designator("R1_6"), Some("R1"));
        assert_eq!(base_designator("R1"), None);
        // A variant's not-fitted parts are not fitted on any copy.
        p.variants.push(crate::StoredVariant { name: "Lite".into(), not_fitted: vec![PartRef::BoardPart { board_part: Id(2), was: "R1".into() }], ..Default::default() });
        let fp = flatten_project(&p, 1).unwrap();
        assert_eq!(fp.variants[0].not_fitted.len(), 7);
        // Errors name the fix.
        p.boards[1].arrays[0].child = "nope".into();
        assert!(flatten(&p, 1).unwrap_err().contains("not a board of this project"));
    }

    /// Remove Unused Pad Shapes on the board holds on each copy, whose vias, pads and parts have
    /// ids of their own.
    #[test]
    fn copies_keep_their_removed_inner_pads() {
        use crate::pcb::{Layer, Via};
        let mut c = child();
        let via = Via { at: pt(mm(4.0), mm(2.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(3), mask: Default::default() };
        let inside = Item { id: Id(5), origin: None, net: Some(NetId(0)), kind: Kind::Via(via.clone()) };
        c.components[0].footprint.items.push(inside);
        c.items.push(Item { id: Id(4), origin: None, net: Some(NetId(0)), kind: Kind::Via(via) }.into());
        c.stripped = vec![Stripped { id: Id(4), pad: None, layers: vec![Layer::Copper(1)] }, Stripped { id: Id(2), pad: Some("1".into()), layers: vec![Layer::Copper(2)] }, Stripped { id: Id(5), pad: None, layers: vec![Layer::Copper(1)] }];
        let mut p = Project::new("P");
        p.boards.push(c.into());
        let arr = EmbeddedBoard { id: Id(10), child: "child".into(), at: Point::ZERO, rows: 1, cols: 2, spacing: pt(mm(12.0), 0), rotation: 0.0, mirror: false };
        // The panel's own record stays with its own via.
        let own = Stripped { id: Id(8), pad: None, layers: vec![Layer::Copper(2)] };
        p.boards.push(Board { id: Id(9), name: "Panel".into(), file: "Panel.ccpcb".into(), arrays: vec![arr], stripped: vec![own.clone()], ..Default::default() }.into());
        p.next_id = 11;
        let f = flatten(&p, 1).unwrap();
        assert_eq!((f.items.len(), f.components.len(), f.stripped.len()), (2, 2, 7));
        assert!(f.components.iter().all(|c| f.stripped_layers(c.footprint.items[1].id, None) == [Layer::Copper(1)]));
        assert!(f.items.iter().all(|i| f.stripped_layers(i.id, None) == [Layer::Copper(1)]));
        assert!(f.components.iter().all(|c| f.stripped_layers(c.id, Some("1")) == [Layer::Copper(2)]));
        assert_eq!(f.stripped[0], own);
    }

    #[test]
    fn copies_rename_the_parts_designator_text() {
        let mut c = child();
        let text = |s: &str| crate::pcb::Item {
            id: Id(6),
            origin: None,
            net: None,
            kind: Kind::Text(crate::pcb::Text { layer: crate::pcb::Layer::TopOverlay, at: Point::ZERO, text: s.into(), height: 1_000_000, width: None, stroke: 100_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None }),
        };
        c.components[0].footprint.items.push(text("R1"));
        c.components[0].footprint.items.push(text("R1X"));
        let mut p = Project::new("P");
        p.boards.push(c.into());
        let arr = EmbeddedBoard { id: Id(10), child: "child".into(), at: Point::ZERO, rows: 1, cols: 2, spacing: pt(mm(12.0), 0), rotation: 0.0, mirror: false };
        p.boards.push(Board { id: Id(9), name: "Panel".into(), file: "Panel.ccpcb".into(), arrays: vec![arr], ..Default::default() }.into());
        p.next_id = 11;
        let f = flatten(&p, 1).unwrap();
        for c in &f.components {
            let texts: Vec<&str> = c.footprint.items.iter().filter_map(|i| match &i.kind { Kind::Text(t) => Some(t.text.as_str()), _ => None }).collect();
            assert_eq!(texts, [c.designator.as_str(), "R1X"], "{}", c.designator);
        }
        assert_eq!(f.components.iter().map(|c| c.designator.as_str()).collect::<Vec<_>>(), ["R1_1", "R1_2"]);
    }

    #[test]
    fn flatten_ids_clear_ids_of_every_object_in_the_project() {
        let make = || {
            let mut p = Project::new("P");
            p.boards.push(child().into());
            let arr = EmbeddedBoard { id: Id(20), child: "child".into(), at: Point::ZERO, rows: 1, cols: 1, spacing: pt(mm(12.0), 0), rotation: 0.0, mirror: false };
            p.boards.push(Board { id: Id(9), name: "Panel".into(), file: "Panel.ccpcb".into(), arrays: vec![arr], ..Default::default() }.into());
            p.next_id = 1;
            p
        };
        let cleared = |p: &Project, high: u64| {
            let f = flatten(p, 1).unwrap();
            f.components.iter().map(|c| c.id.0).chain(f.items.iter().map(|i| i.id.0)).all(|id| id > high)
        };
        let p = make();
        assert!(cleared(&p, 20), "an array id beyond the panel is reused");
        let mut p = make();
        let sheet = crate::sch::Sheet { id: Id(30), items: vec![crate::sch::Item { id: Id(31), origin: None, style: Default::default(), kind: crate::sch::Kind::Junction { at: Point::ZERO } }.into()], ..Default::default() };
        p.sheets.push(sheet.into());
        assert!(cleared(&p, 31), "a sheet item id is reused");
        let mut p = make();
        p.models.push(crate::Model::new(Id(40), "M".into(), vec![]));
        assert!(cleared(&p, 40), "a model id is reused");
        let mut p = make();
        let mut panel = (*p.boards[1]).clone();
        panel.shelved.push(Item { id: Id(50), origin: None, net: None, kind: Kind::Track { layer: crate::pcb::Layer::Copper(0), a: Point::ZERO, b: Point::ZERO, width: 0 } }.into());
        panel.unions.push(crate::pcb::Union { id: Id(51), members: vec![] });
        panel.tunings.push(crate::tuning::Tuning { id: Id(52), origin: None, settings: Default::default(), lanes: vec![] });
        panel.tables.push(crate::pcb::FabTable { id: Id(53), kind: crate::pcb::TableKind::Drill, layer: crate::pcb::Layer::Copper(0), at: Point::ZERO, height: 1_000_000 });
        p.boards[1] = panel.into();
        assert!(cleared(&p, 53), "a shelved item, union, tuning or table id is reused");
    }

    #[test]
    fn a_refused_turn_leaves_the_array_as_it_was() {
        let mut a = EmbeddedBoard { id: Id(10), child: "child".into(), at: pt(mm(5.0), mm(5.0)), rows: 2, cols: 1, spacing: pt(mm(12.0), mm(7.0)), rotation: 10.0, mirror: false };
        let was = a.clone();
        let e = transform_array(&mut a, &|p| pt(p.x + mm(1.0), p.y + mm(2.0)), 30.0).unwrap_err();
        assert!(e.contains("90, 180 or 270"), "{e}");
        assert_eq!(a, was);
    }

    #[test]
    fn a_ring_lists_each_corner_once() {
        let r = [pt(0, 0), pt(mm(10.0), 0), pt(mm(10.0), mm(5.0)), pt(0, mm(5.0))];
        let outline: Vec<Edge> = (0..4).map(|i| Edge::Line { a: r[i], b: r[(i + 1) % 4] }).collect();
        assert_eq!(ring(&outline), r.to_vec());
        let circle = ring(&[Edge::Arc { arc: Arc { centre: Point::ZERO, radius: mm(5.0), start: 0.0, sweep: 360.0 } }]);
        assert!(circle.len() > 2 && circle.first() != circle.last(), "{} points", circle.len());
    }

    #[test]
    fn flatten_project_refuses_a_board_that_is_not_there() {
        let mut p = Project::new("P");
        p.boards.push(child().into());
        let e = flatten_project(&p, 1).unwrap_err();
        assert!(e.contains("no board 1"), "{e}");
    }
}
