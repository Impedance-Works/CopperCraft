//! SchDoc write-back: the same diff as for boards. The original sheet is imported again as a
//! reference, every item is matched with its twin by record index, and only the fields that
//! differ are written into the original `/FileHeader` records.
//!
//! Written back: parts moved, turned or mirrored (with every record they own), designator and
//! parameter values, which of them are shown and where, wires and buses (vertices), junctions, no-ERC marks, bus entries, net labels,
//! power ports, ports, free texts (position, text, orientation), the font of net labels, texts and
//! text frames (the sheet's font table gains an entry when none matches), moved text frames and sheet
//! symbols (position, size, name, file and their entries). New objects are copies of one of their
//! kind already on the sheet (a new part copies a part with the same symbol) with fresh unique
//! ids, or written as on a new sheet when there is none; deleted objects go with everything they own, and OWNERINDEX is renumbered.

use super::ends::{Ends, e5, from_top, way};
use super::new::added::{Added, fits, own_colours};
use super::part_edits::{self, Later};
use super::{Report, fmt_float, fonts, letters, older, shown};
use coppercraft_altium::sch::{PLAIN_POINTS, Record, RecordType as T, SchDoc, mil_e5_to_nm, point_names};
use coppercraft_model::geom::Point;
use coppercraft_model::sch::{Component, Item, Kind, PortIo, PowerStyle, Shape, SheetSymbol, Side, Sheet};
use coppercraft_model::{Origin, Param, Project};
use std::collections::{BTreeMap, BTreeSet};

/// Write coordinate `name` (with `name_FRAC`) as `v` in 1/100000 mil, whole steps as from [`e5`], leaving out zero parts
/// that were not there, as Altium does.
pub(super) fn set_coord(r: &mut Record, name: &str, v: i64) {
    let (units, frac) = (v.div_euclid(1_000_000), v.rem_euclid(1_000_000) / 10);
    let fk = format!("{name}_FRAC");
    if units != 0 || r.get(name).is_some() {
        r.set(name, units.to_string());
    }
    if frac != 0 {
        r.set(&fk, frac.to_string());
    } else if r.get(&fk).is_some() {
        r.remove(&fk);
    }
}

/// Write `name` as `v`, when that is not what it has.
fn put_coord(r: &mut Record, name: &str, v: i64) {
    if r.coord(name).unwrap_or(0) != v {
        set_coord(r, name, v);
    }
}

/// A stored point in nanometres, as the import reads it.
fn point(r: &Record, x: &str, y: &str) -> Point {
    let c = |k: &str| r.coord(k).map_or(0, mil_e5_to_nm);
    Point { x: c(x), y: c(y) }
}

/// Move `name` by `by` nanometres, to the step anything else at that place is written on.
fn shift(r: &mut Record, name: &str, by: i64) {
    if by != 0 {
        let v = r.coord(name).map_or(0, mil_e5_to_nm);
        set_coord(r, name, e5(v + by));
    }
}

fn move_pair(r: &mut Record, x: &str, y: &str, d: Point) {
    shift(r, x, d.x);
    shift(r, y, d.y);
}

fn move_at(r: &mut Record, d: Point) {
    move_pair(r, "LOCATION.X", "LOCATION.Y", d);
}

fn set_at(r: &mut Record, p: Point) {
    set_coord(r, "LOCATION.X", e5(p.x));
    set_coord(r, "LOCATION.Y", e5(p.y));
}

/// Kinds that always have a location and a corner, even when Altium left a zero one out.
fn has_at(k: Option<T>) -> bool {
    matches!(
        k,
        Some(
            T::Component
                | T::Pin
                | T::Label
                | T::Designator
                | T::Line
                | T::Rectangle
                | T::RoundRect
                | T::Arc
                | T::EllipticalArc
                | T::Ellipse
                | T::Piechart
                | T::Image
                | T::TextFrame
                | T::Note
                | T::SheetSymbol
        )
    )
}

fn has_corner(k: Option<T>) -> bool {
    matches!(k, Some(T::Line | T::Rectangle | T::RoundRect | T::Image | T::TextFrame | T::Note))
}

/// Move every point of a record (a sheet symbol or one of its children) by `d`.
fn move_all(r: &mut Record, d: Point) {
    let k = r.kind();
    for (x, y, always) in [("LOCATION.X", "LOCATION.Y", has_at(k)), ("CORNER.X", "CORNER.Y", has_corner(k))] {
        if always || r.coord(x).is_some() || r.coord(y).is_some() {
            move_pair(r, x, y, d);
        }
    }
    for [x, y] in r.points() {
        move_pair(r, &x, &y, d);
    }
}

fn norm(a: f64) -> f64 {
    let a = a.rem_euclid(360.0);
    if (a - 360.0).abs() < 1e-9 { 0.0 } else { a }
}

/// An angle as Altium's ORIENTATION (quarter turns).
pub(super) fn quarter(a: f64) -> Result<i64, &'static str> {
    let q = a.rem_euclid(360.0) / 90.0;
    if (q - q.round()).abs() > 1e-6 {
        return Err("angles other than quarter turns");
    }
    Ok(q.round() as i64 % 4)
}

/// A wire's or bus's width and colour, as Altium's LINEWIDTH and COLOR (BGR).
fn set_line_style(r: &mut Record, style: &coppercraft_model::sch::LineStyle, bus: bool) {
    let (width, color) = crate::sch::line_fields(style, if bus { crate::sch::BUS_WIDTH } else { crate::sch::WIRE_WIDTH });
    set_int(r, "LINEWIDTH", width);
    set_int(r, "COLOR", color);
}

/// Set a whole-number field, leaving it out when zero as Altium does.
pub(super) fn set_int(r: &mut Record, key: &str, v: i64) {
    if r.get_i64(key).unwrap_or(0) != v {
        if v == 0 { r.remove(key) } else { r.set(key, v.to_string()) }
    }
}

fn set_orientation(r: &mut Record, was: f64, now: f64) -> Result<(), &'static str> {
    if quarter(was)? != quarter(now)? {
        set_int(r, "ORIENTATION", quarter(now)?);
    }
    Ok(())
}

fn set_angle(r: &mut Record, key: &str, v: f64) {
    let old = r.get_str(key);
    if (old.as_deref().and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(0.0) - v).abs() < 1e-9 {
        return;
    }
    if v == 0.0 { r.remove(key) } else { r.set(key, fmt_float(v, old.as_deref().unwrap_or(""))) }
}

pub(super) fn set_flag(r: &mut Record, key: &str, on: bool) {
    if r.get_bool(key).unwrap_or(false) != on {
        if on { r.set(key, "T") } else { r.remove(key) }
    }
}

/// Set a text, unless it holds the record separator or a line break.
pub(super) fn put_text(r: &mut Record, key: &str, now: &str) -> Result<(), &'static str> {
    if now.contains(|c: char| c == '|' || c.is_control()) {
        return Err("texts with a | or a line break in them");
    }
    r.set_text(key, now);
    Ok(())
}

fn set_text(r: &mut Record, key: &str, was: &str, now: &str) -> Result<(), &'static str> {
    if was != now { put_text(r, key, now) } else { Ok(()) }
}

fn set_vertices(r: &mut Record, mut a: &[Point], b: &[Point]) {
    if a != b && r.count("LOCATIONCOUNT") > PLAIN_POINTS as i64 {
        // An older CopperCraft wrote this one, not in Altium's form.
        clear_points(r);
        a = &[];
    }
    let resized = a.len() != b.len();
    if resized {
        r.set("LOCATIONCOUNT", b.len().min(PLAIN_POINTS).to_string());
        for n in (b.len()..a.len()).flat_map(|i| point_names(i + 1)) {
            r.remove(&n);
            r.remove(&format!("{n}_FRAC"));
        }
        if b.len() <= PLAIN_POINTS {
            r.remove("EXTRALOCATIONCOUNT");
        }
    }
    for (i, q) in b.iter().enumerate() {
        if resized && i == PLAIN_POINTS {
            r.set("EXTRALOCATIONCOUNT", (b.len() - i).to_string());
        }
        let [x, y] = point_names(i + 1);
        match a.get(i) {
            Some(p) if p == q => {}
            Some(p) => move_pair(r, &x, &y, *q - *p),
            None => {
                set_coord(r, &x, e5(q.x));
                set_coord(r, &y, e5(q.y));
            }
        }
    }
}

/// The records owned by `i`, at any depth, in file order.
pub(super) fn descendants(kids: &[Vec<usize>], i: usize) -> Vec<usize> {
    let mut out = vec![];
    let mut todo = vec![i];
    while let Some(k) = todo.pop() {
        for &c in kids.get(k).map(Vec::as_slice).unwrap_or(&[]) {
            if !out.contains(&c) && c != i {
                out.push(c);
                todo.push(c);
            }
        }
    }
    out.sort_unstable();
    out
}

/// A part's placement: mirror left to right, then quarter turns, then move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Frame {
    at: Point,
    q: i64,
    mirror: bool,
}

fn turn(p: Point, q: i64) -> Point {
    let (x, y) = match q.rem_euclid(4) {
        0 => (p.x, p.y),
        1 => (-p.y, p.x),
        2 => (-p.x, -p.y),
        _ => (p.y, -p.x),
    };
    Point { x, y }
}

impl Frame {
    fn of(r: &Record, rotation: f64, mirror: bool) -> Result<Frame, &'static str> {
        Ok(Frame { at: point(r, "LOCATION.X", "LOCATION.Y"), q: quarter(rotation)?, mirror })
    }
    fn moved(&self, d: Point, rotation: f64, mirror: bool) -> Result<Frame, &'static str> {
        Ok(Frame { at: self.at + d, q: quarter(rotation)?, mirror })
    }
    fn unapply(&self, p: Point) -> Point {
        let p = turn(p - self.at, -self.q);
        if self.mirror { Point { x: -p.x, ..p } } else { p }
    }
    pub(super) fn apply(&self, p: Point) -> Point {
        turn(if self.mirror { Point { x: -p.x, ..p } } else { p }, self.q) + self.at
    }
    /// A sheet angle in the part's own frame, as the import reads it.
    fn to_frame(&self, a: f64) -> f64 {
        let d = a - self.q as f64 * 90.0;
        if self.mirror { 180.0 - d } else { d }
    }
    pub(super) fn sheet_angle(&self, f: f64) -> f64 {
        (if self.mirror { 180.0 - f } else { f }) + self.q as f64 * 90.0
    }
    fn swaps(&self) -> bool {
        self.q % 2 != 0
    }
}

fn swap_coords(r: &mut Record, a: &str, b: &str, b_defaults_to_a: bool) {
    let x = r.coord(a).unwrap_or(0);
    let y = r.coord(b).unwrap_or(if b_defaults_to_a { x } else { 0 });
    if x != y {
        set_coord(r, a, y);
        set_coord(r, b, x);
    }
}

/// Re-place a pin, by its end: that is what a wire meets. Its length stays.
fn place_pin(r: &mut Record, to: impl Fn(Point) -> Point, turned: impl Fn(i64) -> i64, ends: &Ends) {
    let c = r.get_i64("PINCONGLOMERATE").unwrap_or(0);
    let (length, was, now) = (r.coord("PINLENGTH").unwrap_or(0), way(c), way(turned(c & 3)));
    let far = mil_e5_to_nm(length);
    let end = ends.e5(to(point(r, "LOCATION.X", "LOCATION.Y") + Point { x: was.0 * far, y: was.1 * far }));
    put_coord(r, "LOCATION.X", end.0 - now.0 * length);
    put_coord(r, "LOCATION.Y", end.1 - now.1 * length);
    set_int(r, "PINCONGLOMERATE", (c & !3) | turned(c & 3));
}

/// Re-place one record of a part (stored in sheet space) from part frame `o` to `n`.
fn place(r: &mut Record, o: &Frame, n: &Frame, ends: &Ends) {
    let k = r.kind();
    let t = |a: f64| n.sheet_angle(o.to_frame(a));
    let tq = |q: i64| (t(q as f64 * 90.0) / 90.0).round().rem_euclid(4.0) as i64;
    if k == Some(T::Pin) {
        return place_pin(r, |p| n.apply(o.unapply(p)), tq, ends);
    }
    let map = |r: &mut Record, x: &str, y: &str| {
        let q = n.apply(o.unapply(point(r, x, y)));
        put_coord(r, x, e5(q.x));
        put_coord(r, y, e5(q.y));
    };
    for (x, y, always) in [("LOCATION.X", "LOCATION.Y", has_at(k)), ("CORNER.X", "CORNER.Y", has_corner(k))] {
        if always || r.coord(x).is_some() || r.coord(y).is_some() {
            map(r, x, y);
        }
    }
    for [x, y] in r.points() {
        map(r, &x, &y);
    }
    if (o.q, o.mirror) == (n.q, n.mirror) {
        return;
    }
    match k {
        Some(T::Designator | T::Parameter) => {
            let q = r.get_i64("ORIENTATION").unwrap_or(0);
            set_int(r, "ORIENTATION", tq(q));
        }
        // Graphic text turns with the part but is never mirrored.
        Some(T::Label) => {
            let q = r.get_i64("ORIENTATION").unwrap_or(0);
            set_int(r, "ORIENTATION", (q - o.q + n.q).rem_euclid(4));
        }
        Some(T::Arc | T::EllipticalArc | T::Piechart) => {
            let (s, e) = (r.get_f64("STARTANGLE").unwrap_or(0.0), r.get_f64("ENDANGLE").unwrap_or(0.0));
            let span = e - s;
            // Mirrored, the arc runs the other way: its end becomes its start.
            let ns = norm(t(if o.mirror != n.mirror { e } else { s }));
            let ne = if span != 0.0 && span.rem_euclid(360.0) == 0.0 { ns + 360.0 } else { norm(ns + span) };
            set_angle(r, "STARTANGLE", ns);
            set_angle(r, "ENDANGLE", ne);
            if k == Some(T::EllipticalArc) && o.swaps() != n.swaps() {
                swap_coords(r, "RADIUS", "SECONDARYRADIUS", true);
            }
        }
        Some(T::RoundRect) if o.swaps() != n.swaps() => swap_coords(r, "CORNERXRADIUS", "CORNERYRADIUS", false),
        Some(T::Ellipse) if o.swaps() != n.swaps() => swap_coords(r, "RADIUS", "SECONDARYRADIUS", true),
        _ => {}
    }
}

/// Re-place part `i` and every record it owns; false when it has binary records.
fn place_part(doc: &mut SchDoc, kids: &[Vec<usize>], i: usize, o: &Frame, n: &Frame, ends: &Ends) -> Result<(), &'static str> {
    if o == n {
        return Ok(());
    }
    let mut owned = descendants(kids, i);
    if owned.iter().any(|&k| !doc.objects()[k].is_text()) {
        return Err(UNLIKE[1]);
    }
    owned.push(i);
    for k in owned {
        place(&mut doc.objects_mut()[k], o, n, ends);
    }
    let r = &mut doc.objects_mut()[i];
    set_int(r, "ORIENTATION", n.q);
    set_flag(r, "ISMIRRORED", n.mirror);
    Ok(())
}

/// Whether `p` is an Altium parameter, not one of CopperCraft's own (label places, a chosen
/// footprint), which Altium has no record for and which never stop a part being written. Only
/// the names CopperCraft writes: an Altium sheet may have its own that start with `_`.
fn altium_param(p: &&Param) -> bool {
    use coppercraft_model::part_text::{COMMENT_TEXT, DESIGNATOR_TEXT};
    use coppercraft_model::sch::{COMMENT_OFFSET, DESIGNATOR_OFFSET};
    ![DESIGNATOR_OFFSET, COMMENT_OFFSET, DESIGNATOR_TEXT, COMMENT_TEXT, "_Footprint", "_FootprintName", "_Replaced"].contains(&p.name.as_str())
}

/// What of `b`'s own parameters the SchDoc cannot take, so the export has to say so.
fn unwritten(a: Option<&Component>, b: &Component) -> Vec<&'static str> {
    let differs = |name: &str| coppercraft_model::param(&b.params, name) != a.and_then(|a| coppercraft_model::param(&a.params, name));
    let mut out = vec![];
    if differs(coppercraft_model::sch::DESIGNATOR_OFFSET) || differs(coppercraft_model::sch::COMMENT_OFFSET) {
        out.push("where its designator or comment text was moved to");
    }
    let text = |c: &Component, key: &str| {
        let t = coppercraft_model::part_text::get(c, key);
        coppercraft_model::part_text::PartText { font: Default::default(), ..t }
    };
    let changed = |key: &str| match a {
        Some(a) => text(a, key) != text(b, key),
        None => text(b, key) != Default::default(),
    };
    if changed(coppercraft_model::part_text::DESIGNATOR_TEXT) || changed(coppercraft_model::part_text::COMMENT_TEXT) {
        out.push("the place, rotation or size set on its designator or comment text");
    }
    if a.is_none() && b.attrs.locked {
        out.push("its lock");
    }
    out
}

/// The project part `b` was imported before pins kept their Connect To net and symbols their other
/// display modes, or placed from a library without them: Altium's own copy keeps them, so they are
/// no difference.
fn without_unread(a: &Component, b: &Component) -> Component {
    let mut a = a.clone();
    if b.symbol.modes.is_none() {
        a.symbol.modes = None;
    }
    for (p, q) in a.symbol.pins.iter_mut().zip(&b.symbol.pins) {
        if q.hidden_net.is_none() {
            p.hidden_net = None;
        }
        if q.name_font.is_none() {
            p.name_font = None;
        }
        if q.number_font.is_none() {
            p.number_font = None;
        }
    }
    if let Some(shown) = &mut a.shown {
        for t in shown {
            let kept = b.shown.as_ref().is_some_and(|bs| bs.iter().any(|q| q.name.eq_ignore_ascii_case(&t.name) && q.font.is_some()));
            if !kept {
                t.font = None;
            }
        }
    }
    a
}

/// The names of a part's Altium parameters, in order.
fn names(c: &Component) -> impl Iterator<Item = &String> {
    c.params.iter().filter(altium_param).map(|p| &p.name)
}

/// Whether another footprint was chosen for the part than it has in `a`, which rewrites its list.
fn chose_footprint(a: &Component, b: &Component) -> bool {
    ["_Footprint", "_FootprintName"].iter().any(|n| coppercraft_model::param(&a.params, n) != coppercraft_model::param(&b.params, n))
}

/// `b` is `a` with only its placement, designator, description, parameters, shown texts, unique id and
/// CopperCraft's own parameters (with the footprint list a footprint choice rewrites) changed.
fn same_part(a: &Component, b: &Component) -> bool {
    let mut same = without_unread(a, b);
    same.attrs = b.attrs.clone();
    same.placement = b.placement;
    same.designator.clone_from(&b.designator);
    same.unique_id.clone_from(&b.unique_id);
    if !b.description.is_empty() {
        same.description.clone_from(&b.description);
    }
    if chose_footprint(a, b) {
        same.footprints.clone_from(&b.footprints);
    }
    same.params.clone_from(&b.params);
    same.shown.clone_from(&b.shown);
    if same.symbol.pins.len() == b.symbol.pins.len() {
        for (p, q) in same.symbol.pins.iter_mut().zip(&b.symbol.pins) {
            (p.hidden, p.hide_name, p.hide_number) = (q.hidden, q.hide_name, q.hide_number);
            p.number_font.clone_from(&q.number_font);
            p.name_font.clone_from(&q.name_font);
        }
    }
    &same == b
}

/// Write the fonts of a part's shown texts and pins that differ from `a`'s.
fn part_fonts(doc: &mut SchDoc, i: usize, a: &Component, b: &Component, left: &mut Vec<&'static str>) {
    use coppercraft_model::part_text::{self, COMMENT_TEXT, DESIGNATOR_TEXT};
    for (key, designator) in [(DESIGNATOR_TEXT, true), (COMMENT_TEXT, false)] {
        let was = part_text::get(a, key).font;
        let now = part_text::get(b, key).font;
        if was == now {
            continue;
        }
        let name = if designator { "Designator" } else if coppercraft_model::param(&b.params, "Comment").is_some() { "Comment" } else { "Value" };
        let child = doc.children(i).find(|&k| {
            let r = &doc.objects()[k];
            if designator { r.kind() == Some(T::Designator) } else { r.kind() == Some(T::Parameter) && r.get_str("NAME").is_some_and(|n| n.eq_ignore_ascii_case(name)) }
        });
        match (child, now.is_default()) {
            (Some(k), false) => left.extend(fonts::set_key(doc, k, "FONTID", &now, None).err()),
            (Some(k), true) => doc.objects_mut()[k].remove("FONTID"),
            (None, _) => left.push("fonts of part texts the part does not store"),
        }
    }
    if a.shown != b.shown {
        for t in b.shown.iter().flatten() {
            let old = a.shown.as_ref().and_then(|l| l.iter().find(|p| p.name.eq_ignore_ascii_case(&t.name))).map(|p| p.font.clone()).unwrap_or(None);
            if old == t.font {
                continue;
            }
            let child = doc.children(i).find(|&k| {
                let r = &doc.objects()[k];
                if t.name.eq_ignore_ascii_case("Designator") {
                    r.kind() == Some(T::Designator)
                } else {
                    r.kind() == Some(T::Parameter) && r.get_str("NAME").is_some_and(|n| n.eq_ignore_ascii_case(&t.name))
                }
            });
            match (child, &t.font) {
                (Some(k), Some(f)) => left.extend(fonts::set_key(doc, k, "FONTID", f, None).err()),
                (Some(k), None) => doc.objects_mut()[k].remove("FONTID"),
                (None, _) => left.push("fonts of parameters the part does not store"),
            }
        }
    }
    if a.symbol.pins.len() == b.symbol.pins.len() && a.symbol.pins.iter().zip(&b.symbol.pins).any(|(p, q)| p.number_font != q.number_font || p.name_font != q.name_font) {
        let r = &doc.objects()[i];
        let (part, mode) = (b.part.max(1) as i64, r.get_i64("DISPLAYMODE").unwrap_or(0));
        let pins: Vec<usize> = doc.children(i).filter(|&k| {
            let r = &doc.objects()[k];
            let ours = r.get_i64("OWNERPARTID").unwrap_or(0);
            r.kind() == Some(T::Pin) && (ours <= 0 || ours == part && r.get_i64("OWNERPARTDISPLAYMODE").unwrap_or(0) == mode)
        }).collect();
        if pins.len() != b.symbol.pins.len() {
            left.push("fonts of pins with another part or display mode");
        } else {
            for (&rec, (p, q)) in pins.iter().zip(a.symbol.pins.iter().zip(&b.symbol.pins)) {
                for (was, now, conglom, id, size) in [
                    (&p.number_font, &q.number_font, "PINDESIGNATOR_POSITIONCONGLOMERATE", "DESIGNATOR_CUSTOMFONTID", q.number_size),
                    (&p.name_font, &q.name_font, "PINNAME_POSITIONCONGLOMERATE", "NAME_CUSTOMFONTID", q.name_size),
                ] {
                    if was == now {
                        continue;
                    }
                    if let Some(f) = now {
                        let c = doc.objects()[rec].get_i64(conglom).unwrap_or(0);
                        doc.objects_mut()[rec].set(conglom, (c | 16).to_string());
                        left.extend(fonts::set_key(doc, rec, id, f, (size > 0).then_some(size)).err());
                    } else if size > 0 {
                        let c = doc.objects()[rec].get_i64(conglom).unwrap_or(0);
                        doc.objects_mut()[rec].set(conglom, (c | 16).to_string());
                        left.extend(fonts::set_key(doc, rec, id, &coppercraft_model::pcb::TextFont::Stroke, Some(size)).err());
                    } else {
                        let c = doc.objects()[rec].get_i64(conglom).unwrap_or(0);
                        doc.objects_mut()[rec].set(conglom, (c & !16).to_string());
                        doc.objects_mut()[rec].remove(id);
                    }
                }
            }
        }
    }
}

/// Write which pins of part `i` are hidden, and which show their name and number.
fn pins_shown(doc: &mut SchDoc, i: usize, a: &Component, b: &Component) {
    let shown = |c: &Component| c.symbol.pins.iter().map(|p| (p.hidden, p.hide_name, p.hide_number)).collect::<Vec<_>>();
    let (was, now) = (shown(a), shown(b));
    let records = crate::sch::pins_drawn(doc.objects(), doc.children(i), i);
    if was == now || was.len() != now.len() || records.len() != now.len() {
        return;
    }
    for (k, (hidden, no_name, no_number)) in records.into_iter().zip(now).zip(was).filter(|((_, n), w)| n != w).map(|x| x.0) {
        let r = &mut doc.objects_mut()[k];
        let rest = r.get_i64("PINCONGLOMERATE").unwrap_or(0) & !(4 | 8 | 16);
        r.set("PINCONGLOMERATE", (rest | i64::from(hidden) << 2 | i64::from(!no_name) << 3 | i64::from(!no_number) << 4).to_string());
    }
}

/// Write the designator, description, footprint, parameters and shown texts of part `i` that differ
/// from `a`'s. The part stands where `b` has it when `there`, else where `a` has it.
/// The records that takes besides its own go to `later`, and what could not be written to `left`.
fn part_texts(doc: &mut SchDoc, i: usize, a: &Component, b: &Component, there: bool, later: &mut Later, left: &mut Vec<&'static str>) {
    if a.designator != b.designator {
        left.extend(match doc.designator_record(i) {
            Some(k) => put_text(&mut doc.objects_mut()[k], "TEXT", &b.designator).err(),
            None => Some("designators of parts without a designator record"),
        });
    }
    if a.description != b.description && !b.description.is_empty() {
        left.extend(put_text(&mut doc.objects_mut()[i], "COMPONENTDESCRIPTION", &b.description).err());
    }
    if let Some(footprint) = b.footprints.first().filter(|&f| chose_footprint(a, b) && a.footprints.first() != Some(f)) {
        left.extend(later.footprint(doc, i, footprint).err());
    }
    // The Comment that only shows the Value stays when the design does not have it: a new part
    // without a Comment of its own was written with that.
    let mut with = None;
    if let Some(shows) = a.params.iter().find(|p| p.name.eq_ignore_ascii_case("Comment") && p.value == "=Value")
        && super::needs_comment(b) && coppercraft_model::param(&b.params, "Comment").is_none()
    {
        let at = a.params.iter().position(|p| std::ptr::eq(p, shows)).map_or(0, |k| k.min(b.params.len()));
        with.get_or_insert_with(|| b.clone()).params.insert(at, shows.clone());
    }
    let b = with.as_ref().unwrap_or(b);
    let value_changed = coppercraft_model::param(&a.params, "Value") != coppercraft_model::param(&b.params, "Value");
    let [was, has] = [a, b].map(|c| c.params.iter().filter(altium_param).collect::<Vec<_>>());
    let pairs: Vec<(&Param, &Param)> = if names(a).eq(names(b)) {
        was.into_iter().zip(has).collect()
    } else {
        left.extend(later.params(doc, i, &was, &has).err());
        part_edits::same_params(&was, &has)
    };
    for (p, q) in pairs {
        let now = if q.name.eq_ignore_ascii_case("Comment") && q.value.is_empty() {
            coppercraft_model::param(&b.params, "Value").filter(|v| !v.is_empty()).map_or("", |_| "=Value")
        } else {
            q.value.as_str()
        };
        let same = p.value == now || p.value == q.value && !value_changed;
        if p.name == q.name && same {
            continue;
        }
        let named = |same: fn(&str, &str) -> bool| doc.children(i).find(|&k| doc.objects()[k].kind() == Some(T::Parameter) && doc.objects()[k].get_str("NAME").is_some_and(|n| same(&n, &p.name)));
        left.extend(match named(|a, b| a == b).or_else(|| named(str::eq_ignore_ascii_case)) {
            Some(k) => {
                let r = &mut doc.objects_mut()[k];
                // The same name in other capitals is no new parameter.
                let name = if p.name == q.name { Ok(()) } else { put_text(r, "NAME", &q.name) };
                name.and_then(|()| if same { Ok(()) } else { put_text(r, "TEXT", now) }).err()
            }
            None => Some("parameters the part does not store"),
        });
    }
    let placed = if there { b.placement } else { a.placement };
    match Frame::of(&doc.objects()[i], placed.rotation, placed.mirror) {
        Ok(f) => left.extend(shown::write(doc, i, &f, a, b, later)),
        Err(e) if a.shown != b.shown => left.push(e),
        Err(_) => {}
    }
}

/// Write a part's Type. A sheet imported before the Type was read has Standard for every part, so
/// going back to Standard is refused: it would wipe a type set in Altium.
fn put_part_type(r: &mut Record, kind: coppercraft_model::sch::PartType) -> Result<(), &'static str> {
    let (key, n) = crate::part_type::field(kind)?.ok_or("part Types set back to Standard (set the Type the part has in Altium, or make it Standard there)")?;
    crate::part_type::FIELDS.iter().for_each(|f| r.remove(f));
    r.set(key, n.to_string().into_bytes());
    Ok(())
}

/// Write the Design Item ID and Type of `b` on record `r` of part `a`. `new` is a part Altium has not
/// seen, on a sheet whose import read both: none set is then its library reference, and Standard.
fn part_data(r: &mut Record, a: &Component, b: &Component, new: bool) -> Vec<&'static str> {
    let mut left = vec![];
    // An empty ID leaves the record's own alone: a sheet imported before the ID was read has none,
    // and must not wipe Altium's.
    if (new || !b.attrs.design_item_id.is_empty()) && b.design_item_id() != a.design_item_id() {
        left.extend(put_text(r, "DESIGNITEMID", b.design_item_id()).err());
    }
    if a.attrs.kind != b.attrs.kind {
        if new && b.attrs.kind == Default::default() {
            crate::part_type::FIELDS.iter().for_each(|f| r.remove(f));
        } else {
            left.extend(put_part_type(r, b.attrs.kind).err());
        }
    }
    left
}

/// Write what changed of part `i` from `a` to `b`: all that can be, as its wires are written where
/// they now are. Returns what could not be written, and whether the part is where `b` has it.
pub(super) fn component(doc: &mut SchDoc, kids: &[Vec<usize>], i: usize, a: &Component, b: &Component, later: &mut Later, ends: &Ends) -> (Vec<&'static str>, bool) {
    let mut left = part_data(&mut doc.objects_mut()[i], a, b, false);
    let same = coppercraft_model::sch::PartAttrs { design_item_id: b.attrs.design_item_id.clone(), kind: b.attrs.kind, library: b.attrs.library.clone(), ..a.attrs.clone() };
    if same != b.attrs {
        left.push("part locks (unlock them, or edit the SchDoc in Altium)");
    }
    if !same_part(a, b) {
        left.push("part symbols and footprints that were not chosen for the part");
    }
    pins_shown(doc, i, a, b);
    let o = Frame::of(&doc.objects()[i], a.placement.rotation, a.placement.mirror);
    let placed = o.and_then(|o| place_part(doc, kids, i, &o, &o.moved(b.placement.at - a.placement.at, b.placement.rotation, b.placement.mirror)?, ends));
    let there = placed.is_ok() || a.placement == b.placement;
    if a.placement != b.placement {
        left.extend(placed.err());
    }
    part_texts(doc, i, a, b, there, later, &mut left);
    part_fonts(doc, i, a, b, &mut left);
    left.dedup();
    (left, there)
}

const IO: [PortIo; 4] = [PortIo::Unspecified, PortIo::Output, PortIo::Input, PortIo::Bidirectional];
const SIDES: [Side; 4] = [Side::Left, Side::Right, Side::Top, Side::Bottom];
const STYLES: [PowerStyle; 11] = PowerStyle::ALL;

fn index_of<X: PartialEq>(all: &[X], x: &X) -> i64 {
    all.iter().position(|y| y == x).unwrap_or(0) as i64
}

fn sheet_symbol(doc: &mut SchDoc, kids: &[Vec<usize>], i: usize, a: &SheetSymbol, b: &SheetSymbol, ends: &Ends) -> Result<(), &'static str> {
    if a.entries.len() != b.entries.len() {
        return Err("added or removed sheet entries");
    }
    let mut owned = descendants(kids, i);
    if owned.iter().any(|&k| !doc.objects()[k].is_text()) {
        return Err("sheet symbols with binary records");
    }
    let d = b.at - a.at;
    if d != Point::ZERO {
        owned.push(i);
        for &k in &owned {
            move_all(&mut doc.objects_mut()[k], d);
        }
    }
    let child = |doc: &SchDoc, t: T| kids[i].iter().copied().find(|&k| doc.objects()[k].kind() == Some(t));
    for (t, was, now) in [(T::SheetName, &a.name, &b.name), (T::FileName, &a.file, &b.file)] {
        if was != now {
            let k = child(doc, t).ok_or("sheet symbols without a name or file record")?;
            // Altium has \ between folders.
            let now = if t == T::FileName { now.replace('/', "\\") } else { now.clone() };
            put_text(&mut doc.objects_mut()[k], "TEXT", &now)?;
        }
    }
    let entries: Vec<usize> = kids[i].iter().copied().filter(|&k| doc.objects()[k].kind() == Some(T::SheetEntry)).collect();
    // An entry left where it was on its side has the exact distance in the file, the model not.
    let was = |k: usize| mil_e5_to_nm(doc.objects()[k].get_i64("DISTANCEFROMTOP").unwrap_or(0) * 10_000_000 + doc.objects()[k].get_i64("DISTANCEFROMTOP_FRAC1").unwrap_or(0) * 10);
    let places: Vec<(Side, i64)> = entries.iter().zip(&a.entries).zip(&b.entries).map(|((&k, p), q)| (q.side, if p.offset == q.offset { was(k) } else { q.offset })).collect();
    let (size, down) = ends.edges(b.at, b.size, &places);
    let r = &mut doc.objects_mut()[i];
    put_coord(r, "XSIZE", size.0);
    put_coord(r, "YSIZE", size.1);
    for (((&k, p), q), down) in entries.iter().zip(&a.entries).zip(&b.entries).zip(down) {
        let r = &mut doc.objects_mut()[k];
        set_text(r, "NAME", &p.name, &q.name)?;
        if p.io != q.io {
            set_int(r, "IOTYPE", index_of(&IO, &q.io));
        }
        if p.side != q.side {
            set_int(r, "SIDE", index_of(&SIDES, &q.side));
        }
        let (steps, rest) = from_top(down);
        set_int(r, "DISTANCEFROMTOP", steps);
        set_int(r, "DISTANCEFROMTOP_FRAC1", rest);
    }
    Ok(())
}

/// Write the border and fill colours of a port that differ from those its record has.
fn port_colours(r: &mut Record, was: &coppercraft_model::sch::Style, now: &coppercraft_model::sch::Style) {
    for (key, usual, was, now) in [("COLOR", super::PORT_LINE, was.color, now.color), ("AREACOLOR", super::PORT_FILL, was.fill, now.fill)] {
        if was != now {
            set_int(r, key, now.map_or(usual, |c| i64::from(crate::sch::rgb(c.into()))));
        }
    }
}

/// The record colour of a port's name.
pub(super) fn port_text(p: &coppercraft_model::sch::Port) -> i64 {
    p.text_color.map_or(super::PORT_LINE, |c| i64::from(crate::sch::rgb(c.into())))
}

/// What of a sheet Altium's file does not get in full.
pub(super) fn sheet_warnings(file: &str, sheet: &Sheet) -> Vec<String> {
    off_sheet_warning(file, sheet).into_iter().chain(typed_parameter_warning(file, sheet)).collect()
}

/// The texts of `items`, all new in the file, that hold a `|`, which ends a value in Altium's
/// records: they are written with a `?`.
pub(super) fn bar_warning<'a>(file: &str, items: impl Iterator<Item = &'a Item>) -> Option<String> {
    let has = items.filter(|i| serde_json::to_string(&i.kind).is_ok_and(|s| s.contains('|')));
    let mut names: Vec<&str> = has.map(|i| if let Kind::Component(c) = &i.kind { c.designator.as_str() } else { i.kind.title() }).collect();
    names.sort_unstable();
    names.dedup();
    (!names.is_empty()).then(|| format!("{file}: {} has a | in its texts, which Altium's records cannot hold: it was written as ?", names.join(", ")))
}

/// Parameters go out as text: where a SchDoc keeps their type is not known.
fn typed_parameter_warning(file: &str, sheet: &Sheet) -> Option<String> {
    let mut names: Vec<&str> = sheet.items.iter().filter_map(|i| if let Kind::ParameterSet(p) = &i.kind { Some(p.types.keys().map(String::as_str)) } else { None }).flatten().collect();
    names.sort_unstable();
    names.dedup();
    (!names.is_empty()).then(|| format!("{file}: parameter {} is written without its type, so Altium has it as a String: set the type there in the directive's Properties", names.join(", ")))
}

/// Altium's off sheet connectors are not written: they go out as Unspecified ports, and Unspecified
/// sheet entries. Names them.
fn off_sheet_warning(file: &str, sheet: &Sheet) -> Option<String> {
    let mut names: Vec<&str> = sheet.items.iter().flat_map(|i| match &i.kind {
        Kind::Port(p) if p.io == PortIo::OffSheet => vec![p.name.as_str()],
        Kind::SheetSymbol(s) => s.entries.iter().filter(|e| e.io == PortIo::OffSheet).map(|e| e.name.as_str()).collect(),
        _ => vec![],
    }).collect();
    names.sort_unstable();
    names.dedup();
    (!names.is_empty()).then(|| format!("{file}: off-sheet connector {} is written as an Unspecified port, so Altium may not join it across sheets: replace it in Altium with a power port of the same name on every sheet that uses it, before you update the board", names.join(", ")))
}

/// Write a text frame's or note's changes into its record.
fn text_frame(r: &mut Record, a: &coppercraft_model::sch::TextFrame, b: &coppercraft_model::sch::TextFrame) -> Result<(), &'static str> {
    if !same_size(a.size, b.size) || (a.note, a.style.underline) != (b.note, b.style.underline) {
        return Err("text frame sizes, underlines and note status");
    }
    if a.style.collapsed != b.style.collapsed {
        set_flag(r, "COLLAPSED", b.style.collapsed);
    }
    move_at(r, b.a - a.a);
    move_pair(r, "CORNER.X", "CORNER.Y", b.b - a.b);
    if a.color != b.color {
        match b.color {
            Some(c) => r.set("TEXTCOLOR", crate::sch::rgb(c.into()).to_string()),
            None => r.remove("TEXTCOLOR"),
        }
    }
    if a.style.align != b.style.align {
        set_int(r, "ALIGNMENT", crate::sch::align_code(b.style.align));
    }
    for (key, was, now) in [("COLOR", a.style.border_color, b.style.border_color), ("AREACOLOR", a.style.fill_color, b.style.fill_color)] {
        if let Some(c) = now.filter(|_| was != now) {
            r.set(key, crate::sch::rgb(c.into()).to_string());
        }
    }
    if a.style.no_wrap != b.style.no_wrap {
        set_flag(r, "WORDWRAP", !b.style.no_wrap);
    }
    set_text(r, "TEXT", &a.text.replace('\n', "~1"), &b.text.replace('\n', "~1"))?;
    set_text(r, "AUTHOR", &a.author, &b.author)?;
    set_flag(r, "SHOWBORDER", b.border);
    set_flag(r, "ISSOLID", b.fill);
    Ok(())
}

/// Whether an object looks in the file as it does here: `was` is its style there. One placed here
/// leaves open what an export then writes in so many words: the usual colours, and that a shape
/// without a fill has none.
fn same_style(was: &coppercraft_model::sch::Style, it: &Item) -> bool {
    use super::new::{BODY, LINE};
    let usual = |was: Option<u32>, now: Option<u32>, record: i64| was == now || now.is_none() && was == Some(crate::sch::rgb(record));
    let filled = matches!(&it.kind, Kind::Shape(Shape::Rect { filled: true, .. } | Shape::RoundRect { filled: true, .. } | Shape::Polygon { filled: true, .. } | Shape::Ellipse { filled: true, .. }));
    was.dash == it.style.dash && (was.hollow == it.style.hollow || !filled) && usual(was.color, it.style.color, LINE) && usual(was.fill, it.style.fill, BODY)
}

/// Whether two text sizes are one in the file, which has whole points only.
fn same_size(a: i64, b: i64) -> bool {
    let points = |size: i64| {
        let size = if size > 0 { size } else { coppercraft_model::sch_look::TEXT_H };
        (size + 127_000) / 254_000
    };
    points(a) == points(b)
}

/// Write one item's changes into record `i`; the error names what could not be written.
pub(super) fn write_item(doc: &mut SchDoc, kids: &[Vec<usize>], i: usize, was: &Kind, now: &Kind, ends: &Ends) -> Result<(), &'static str> {
    if let (Kind::SheetSymbol(a), Kind::SheetSymbol(b)) = (was, now) {
        return sheet_symbol(doc, kids, i, a, b, ends);
    }
    let r = &mut doc.objects_mut()[i];
    if !r.is_text() {
        return Err("binary records");
    }
    match (was, now) {
        (Kind::Wire { points: a, style: sa }, Kind::Wire { points: b, style: sb }) | (Kind::Bus { points: a, style: sa }, Kind::Bus { points: b, style: sb }) => {
            if b.len() < 2 {
                return Err("wires with fewer than two points");
            }
            set_vertices(r, a, b);
            if sa != sb {
                set_line_style(r, sb, matches!(now, Kind::Bus { .. }));
            }
        }
        (Kind::Junction { at: a }, Kind::Junction { at: b }) | (Kind::NoErc { at: a, violation: None }, Kind::NoErc { at: b, violation: None }) => move_at(r, *b - *a),
        (Kind::BusEntry { a, b }, Kind::BusEntry { a: c, b: d }) | (Kind::CompileMask { a, b }, Kind::CompileMask { a: c, b: d }) => {
            move_at(r, *c - *a);
            move_pair(r, "CORNER.X", "CORNER.Y", *d - *b);
        }
        (Kind::NetLabel(a), Kind::NetLabel(b)) => {
            if !same_size(a.size, b.size) {
                return Err("net label sizes");
            }
            move_at(r, b.at - a.at);
            set_text(r, "TEXT", &a.text, &b.text)?;
            set_orientation(r, a.angle, b.angle)?;
            if a.justify != b.justify {
                set_int(r, "JUSTIFICATION", super::new::justification(b.justify));
            }
        }
        (Kind::PowerPort(a), Kind::PowerPort(b)) => {
            if a.label != b.label {
                return Err("power port label offsets");
            }
            move_at(r, b.at - a.at);
            set_text(r, "TEXT", &a.net, &b.net)?;
            set_orientation(r, a.angle, b.angle)?;
            if a.style != b.style {
                set_int(r, "STYLE", index_of(&STYLES, &b.style));
            }
            if a.show_net != b.show_net {
                r.set("SHOWNETNAME", if b.show_net { "T" } else { "F" });
            }
        }
        (Kind::Port(a), Kind::Port(b)) => {
            if (a.width, a.height, a.vertical, a.style, a.align) != (b.width, b.height, b.vertical, b.style, b.align) {
                return Err("port sizes and styles");
            }
            move_at(r, b.at - a.at);
            if a.at != b.at {
                put_coord(r, "WIDTH", ends.width(b));
            }
            set_text(r, "NAME", &a.name, &b.name)?;
            if a.io != b.io {
                set_int(r, "IOTYPE", index_of(&IO, &b.io));
            }
            if a.text_color != b.text_color {
                set_int(r, "TEXTCOLOR", port_text(b));
            }
        }
        (Kind::Text(a), Kind::Text(b)) if r.kind() == Some(T::Label) => {
            if !same_size(a.size, b.size) || a.justify != b.justify {
                return Err("text sizes and justification");
            }
            move_at(r, b.at - a.at);
            set_text(r, "TEXT", &a.text, &b.text)?;
            set_orientation(r, a.angle, b.angle)?;
        }
        // A text frame imports as text at its top left corner: it can move as a whole.
        (Kind::Text(a), Kind::Text(b)) if (a.text.as_str(), a.size, a.angle, a.justify) == (b.text.as_str(), b.size, b.angle, b.justify) => {
            let d = b.at - a.at;
            move_at(r, d);
            move_pair(r, "CORNER.X", "CORNER.Y", d);
        }
        (Kind::Text(_), Kind::Text(_)) => return Err("text frame edits other than moves"),
        (Kind::TextFrame(a), Kind::TextFrame(b)) => text_frame(r, a, b)?,
        (Kind::Image(a), Kind::Image(b)) if a.hash == b.hash => {
            set_at(r, Point { x: b.a.x.min(b.b.x), y: b.a.y.min(b.b.y) });
            set_coord(r, "CORNER.X", e5(b.a.x.max(b.b.x)));
            set_coord(r, "CORNER.Y", e5(b.a.y.max(b.b.y)));
            set_flag(r, "KEEPASPECT", b.keep_aspect);
            set_flag(r, "BORDERON", b.border);
        }
        (Kind::Image(_), Kind::Image(_)) => return Err("replaced pictures"),
        (Kind::Shape(_), Kind::Shape(_)) => return Err("sheet graphics"),
        (Kind::ParameterSet(_), Kind::ParameterSet(_)) => return Err("moved or changed net classes and other net parameters (directives)"),
        (Kind::Blanket(_), Kind::Blanket(_)) => return Err("blankets"),
        _ => return Err("objects that changed kind"),
    }
    match (was, now) {
        (Kind::NetLabel(a), Kind::NetLabel(b)) if a.font != b.font => fonts::set_face(doc, i, &b.font),
        (Kind::Text(a), Kind::Text(b)) if a.font != b.font => fonts::set_face(doc, i, &b.font),
        (Kind::TextFrame(a), Kind::TextFrame(b)) if a.font != b.font => fonts::set_face(doc, i, &b.font),
        _ => Ok(()),
    }
}

/// The name Altium knows a bundled family by: Liberation Sans has Arial's metrics, and Windows
/// has no JetBrains Mono.
pub(super) fn altium_family(family: &str) -> &str {
    match family {
        "Liberation Sans" => "Arial",
        "JetBrains Mono" => "Courier New",
        f => f,
    }
}

/// Whether `r` is the hidden parameter whose text is the id of its pin.
fn is_pin_id(r: &Record) -> bool {
    r.kind() == Some(T::Parameter) && r.get_str("NAME").as_deref() == Some("PinUniqueId")
}

/// Every unique id in the file, those of pins too.
pub(super) fn unique_ids(doc: &SchDoc) -> BTreeSet<String> {
    doc.header.records.iter().chain(doc.additional.iter().flat_map(|a| &a.records)).flat_map(|r| [r.get_str("UNIQUEID"), r.get_str("TEXT").filter(|_| is_pin_id(r))]).flatten().collect()
}

/// A copy of a record as a new object: its own unique id, and no index in the sheet (Altium
/// numbers it on load).
fn fresh(r: &mut Record, ids: &mut BTreeSet<String>, seed: &str) {
    r.remove("INDEXINSHEET");
    if r.get("UNIQUEID").is_some() {
        r.set("UNIQUEID", new_id(ids, seed));
    }
    if is_pin_id(r) {
        r.set("TEXT", new_id(ids, seed));
    }
}

/// A unique id that is not in `ids` yet.
pub(super) fn new_id(ids: &mut BTreeSet<String>, seed: &str) -> String {
    let id = (0..).map(|k| letters(seed, k)).find(|id| !ids.contains(id)).unwrap_or_default();
    ids.insert(id.clone());
    id
}

/// Drop every point field of a record, before writing the new object's own.
fn clear_points(r: &mut Record) {
    let keys: Vec<String> = r
        .fields()
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| {
            let u = k.to_ascii_uppercase();
            let base = u.trim_end_matches("_FRAC");
            let base = base.strip_prefix("EXTRA").or(base.strip_prefix('E')).unwrap_or(base);
            base.starts_with("LOCATION") || base.starts_with("CORNER.") || ((base.starts_with('X') || base.starts_with('Y')) && base.len() > 1 && base[1..].bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    for k in keys {
        r.remove(&k);
    }
}

/// Whether `t` (a reference item) can be the pattern for new item `k`: same kind and look.
fn pattern(t: &Kind, k: &Kind) -> bool {
    match (t, k) {
        (Kind::NetLabel(a), Kind::NetLabel(b)) => same_size(a.size, b.size),
        (Kind::PowerPort(a), Kind::PowerPort(b)) => a.style == b.style,
        (Kind::Port(a), Kind::Port(b)) => a.vertical == b.vertical,
        (Kind::Text(a), Kind::Text(b)) => same_size(a.size, b.size) && a.justify == b.justify,
        (Kind::TextFrame(a), Kind::TextFrame(b)) => same_size(a.size, b.size) && (a.note, a.style.underline) == (b.note, b.style.underline),
        _ => std::mem::discriminant(t) == std::mem::discriminant(k),
    }
}

/// Why [`add`] can find nothing on the sheet to copy: such an object is written as on a new sheet.
const UNLIKE: [&str; 5] = ["new parts unlike every part already on the sheet", "parts with binary records", "new objects of a kind or look the sheet has none of to copy", "new objects of this kind", super::shown::USUAL];

/// Pictures added to a sheet: their `Storage` blocks, and the file name each hash went under.
#[derive(Default)]
struct Pictures {
    blocks: Vec<Vec<u8>>,
    named: BTreeMap<String, String>,
}

/// Append new item `it` as a copy of a like object that is on the sheet, from its record in `old`:
/// the file's objects before this export changed any. `read` is false on a sheet imported before
/// part Types were read.
#[allow(clippy::too_many_arguments)]
fn add(doc: &mut SchDoc, old: &[Record], kids: &[Vec<usize>], refs: &[(usize, &Item)], it: &Kind, ids: &mut BTreeSet<String>, seed: &str, images: &BTreeMap<String, Vec<u8>>, pics: &mut Pictures, ends: &Ends, read: bool) -> Result<(), &'static str> {
    if let Kind::Image(m) = it {
        let png = images.get(&m.hash).ok_or("pictures missing from the project")?;
        let name = super::new::picture_name(&m.hash);
        let mut r = super::new::picture_record(m, &name);
        fresh(&mut r, ids, seed);
        doc.header.records.push(r);
        if pics.named.insert(m.hash.clone(), name.clone()).is_none() {
            pics.blocks.push(super::new::storage_block(&name, png));
        }
        return Ok(());
    }
    if let Kind::CompileMask { a, b } = it {
        let mut r = super::new::mask_record(*a, *b);
        fresh(&mut r, ids, seed);
        doc.header.records.push(r);
        return Ok(());
    }
    let like = |want: Option<T>| {
        refs.iter().find(|(i, t)| pattern(&t.kind, it) && old[*i].is_text() && want.is_none_or(|w| old[*i].kind() == Some(w))).map(|(i, _)| *i)
    };
    if let Kind::Component(c) = it {
        // A part with a Value and no Comment of its own is written as on a new sheet, so its
        // comment is there even when the parts this sheet has to copy have none.
        if super::needs_comment(c) {
            return Err(UNLIKE[0]);
        }
        // The most alike, as its record also has what is not read, such as the library it is from.
        let differs = |set: bool, same: bool| (read || set) && !same;
        let (ti, tc) = refs
            .iter()
            .filter_map(|(i, t)| match &t.kind {
                Kind::Component(tc) if same_part(tc, c) => Some((*i, tc)),
                _ => None,
            })
            .min_by_key(|(_, tc)| {
                let (id, kind) = (tc.design_item_id() == c.design_item_id(), tc.attrs.kind == c.attrs.kind);
                (!names(tc).eq(names(c)), differs(!c.attrs.design_item_id.is_empty(), id), differs(c.attrs.kind != Default::default(), kind), tc.params != c.params)
            })
            .ok_or(UNLIKE[0])?;
        let mut tree = vec![ti];
        tree.extend(descendants(kids, ti));
        if tree.iter().any(|&k| !old[k].is_text()) {
            return Err(UNLIKE[1]);
        }
        let base = doc.objects().len();
        let at: BTreeMap<usize, usize> = tree.iter().enumerate().map(|(k, &o)| (o, base + k)).collect();
        let o = Frame::of(&old[ti], tc.placement.rotation, tc.placement.mirror)?;
        let n = o.moved(c.placement.at - tc.placement.at, c.placement.rotation, c.placement.mirror)?;
        for (k, &src) in tree.iter().enumerate() {
            let mut r = old[src].clone();
            if let Some(&m) = r.owner_index().and_then(|w| at.get(&w)) {
                r.set("OWNERINDEX", m.to_string());
            }
            place(&mut r, &o, &n, ends);
            if k == 0 {
                set_int(&mut r, "ORIENTATION", n.q);
                set_flag(&mut r, "ISMIRRORED", n.mirror);
            }
            fresh(&mut r, ids, &format!("{seed}/{k}"));
            doc.header.records.push(r);
        }
        let mut tc = tc.clone();
        if !read {
            older::unread(&mut tc.attrs.kind, &c.attrs.kind);
        }
        let mut later = Later::default();
        let mut left = part_data(&mut doc.objects_mut()[base], &tc, c, read);
        part_texts(doc, base, &tc, c, true, &mut later, &mut left);
        pins_shown(doc, base, &tc, c);
        let gone = std::mem::take(&mut later.gone);
        later.insert(doc, &BTreeSet::new());
        delete(doc, &[], &gone);
        part_fonts(doc, base, &tc, c, &mut left);
        return left.first().map_or(Ok(()), |what| Err(*what));
    }
    if matches!(it, Kind::PowerPort(p) if p.label != Point::default()) {
        return Err("power port label offsets");
    }
    let want = matches!(it, Kind::Text(_)).then_some(T::Label);
    let ti = like(want).ok_or(UNLIKE[2])?;
    let mut r = old[ti].clone();
    clear_points(&mut r);
    match it {
        Kind::Wire { points, style } | Kind::Bus { points, style } => {
            if points.len() < 2 {
                return Err("wires with fewer than two points");
            }
            set_line_style(&mut r, style, matches!(it, Kind::Bus { .. }));
            set_vertices(&mut r, &[], points);
        }
        Kind::Junction { at } | Kind::NoErc { at, violation: None } => set_at(&mut r, *at),
        Kind::BusEntry { a, b } => {
            set_at(&mut r, *a);
            set_coord(&mut r, "CORNER.X", e5(b.x));
            set_coord(&mut r, "CORNER.Y", e5(b.y));
        }
        Kind::NetLabel(l) => {
            set_at(&mut r, l.at);
            put_text(&mut r, "TEXT", &l.text)?;
            set_int(&mut r, "ORIENTATION", quarter(l.angle)?);
            set_int(&mut r, "JUSTIFICATION", super::new::justification(l.justify));
        }
        Kind::PowerPort(p) => {
            set_at(&mut r, p.at);
            put_text(&mut r, "TEXT", &p.net)?;
            set_int(&mut r, "ORIENTATION", quarter(p.angle)?);
            r.set("SHOWNETNAME", if p.show_net { "T" } else { "F" });
        }
        Kind::Port(p) => {
            set_at(&mut r, p.at);
            put_text(&mut r, "NAME", &p.name)?;
            set_int(&mut r, "IOTYPE", index_of(&IO, &p.io));
            set_int(&mut r, "STYLE", p.style_code());
            set_int(&mut r, "ALIGNMENT", p.align.code());
            set_int(&mut r, "TEXTCOLOR", port_text(p));
            set_coord(&mut r, "WIDTH", ends.width(p));
            set_coord(&mut r, "HEIGHT", e5(p.height));
        }
        Kind::Text(t) => {
            set_at(&mut r, t.at);
            put_text(&mut r, "TEXT", &t.text)?;
            set_int(&mut r, "ORIENTATION", quarter(t.angle)?);
        }
        Kind::TextFrame(f) => {
            set_at(&mut r, f.a);
            set_coord(&mut r, "CORNER.X", e5(f.b.x));
            set_coord(&mut r, "CORNER.Y", e5(f.b.y));
            put_text(&mut r, "TEXT", &f.text.replace('\n', "~1"))?;
            if f.note {
                put_text(&mut r, "AUTHOR", &f.author)?;
            }
            set_flag(&mut r, "SHOWBORDER", f.border);
            set_flag(&mut r, "ISSOLID", f.fill);
            if let Some(c) = f.color {
                set_int(&mut r, "TEXTCOLOR", i64::from(crate::sch::rgb(c.into())));
            }
            if crate::sch::frame_align(r.get_i64("ALIGNMENT").unwrap_or(0)) != f.style.align {
                set_int(&mut r, "ALIGNMENT", crate::sch::align_code(f.style.align));
            }
            for (key, colour) in [("COLOR", f.style.border_color), ("AREACOLOR", f.style.fill_color)] {
                if let Some(c) = colour {
                    set_int(&mut r, key, i64::from(crate::sch::rgb(c.into())));
                }
            }
            if f.style.no_wrap {
                set_flag(&mut r, "WORDWRAP", false);
            }
            set_flag(&mut r, "COLLAPSED", f.is_collapsed());
        }
        _ => return Err(UNLIKE[3]),
    }
    fresh(&mut r, ids, seed);
    doc.header.records.push(r);
    // The copy has its pattern's font; give it its own.
    let new = doc.objects().len() - 1;
    match (it, &refs.iter().find(|(i, _)| *i == ti).map(|(_, t)| &t.kind)) {
        (Kind::NetLabel(l), Some(Kind::NetLabel(t))) if l.font != t.font => fonts::set_face(doc, new, &l.font),
        (Kind::Text(l), Some(Kind::Text(t))) if l.font != t.font => fonts::set_face(doc, new, &l.font),
        (Kind::TextFrame(l), Some(Kind::TextFrame(t))) if l.font != t.font => fonts::set_face(doc, new, &l.font),
        _ => Ok(()),
    }
}

/// Remove objects `gone` (indices into the objects) and everything they own, renumbering
/// OWNERINDEX. Returns how many records went.
fn delete(doc: &mut SchDoc, kids: &[Vec<usize>], gone: &[usize]) -> usize {
    let mut del: BTreeSet<usize> = BTreeSet::new();
    for &g in gone {
        del.insert(g);
        del.extend(descendants(kids, g));
    }
    let mut k = 0;
    doc.header.records.retain(|_| {
        k += 1;
        k == 1 || !del.contains(&(k - 2))
    });
    for r in doc.objects_mut() {
        if let Some(o) = r.owner_index() {
            let n = o - del.range(..o).count();
            if n != o {
                r.set("OWNERINDEX", n.to_string());
            }
        }
    }
    del.len()
}

/// The warning for a part written without some of CopperCraft's changes to it.
fn left_out(file: &str, c: &Component, what: &[&str]) -> Option<String> {
    (!what.is_empty()).then(|| format!("{file}: part {} was written back, but not {} (Altium's copy keeps its own: change it there)", c.designator, what.join(" or ")))
}

/// The warning for a part that has another in its place here, and in the file has not.
fn still_the_old(file: &str, c: &Component, why: &str) -> String {
    format!("{file}: {} was replaced here, and in the SchDoc is still the old part ({why}), though the wires are written as they now are: replace it in Altium too", c.designator)
}

/// What to call an object in a warning; one without a name of its own by where it is.
pub(super) fn named(it: &Item) -> String {
    let name = coppercraft_model::frame::item_name(it);
    if !name.starts_with("a ") && !name.starts_with("an ") {
        return name;
    }
    let at = super::stacking::area(it).centre();
    format!("{name} at {:.2}, {:.2} mm", at.x as f64 / 1e6, at.y as f64 / 1e6)
}

/// The warning for edits to `objects` that the SchDoc does not hold.
fn not_written(file: &str, what: &str, mut objects: Vec<String>) -> String {
    const MOST: usize = 12;
    let more = objects.len().saturating_sub(MOST);
    objects.truncate(MOST);
    if more > 0 {
        objects.push(format!("{more} more"));
    }
    let list = if objects.is_empty() { String::new() } else { format!(": {}", objects.join(", ")) };
    format!("{file}: edits were not written back ({what} are not written to SchDoc yet){list}. Make them in Altium")
}

/// Write `sheet` into `doc`, the SchDoc it was imported from. `imported` is the project as that
/// import made it (its name and parameters).
/// Returns the new `Storage` stream when pictures were added (the caller patches it in).
pub(super) fn write_sheet(project: &Project, imported: &Project, sheet: &Sheet, doc: &mut SchDoc, whole: &mut Added, report: &mut Report) -> Option<Vec<u8>> {
    let file = sheet.file.as_str();
    let mut scratch = imported.clone();
    let mut reference = crate::sch::sheet(&mut scratch, doc, file, &mut vec![]);
    // As the import did: a path to another folder is not in the project, and is no edit.
    coppercraft_model::altium_link::plain_symbols(&mut reference, &BTreeMap::new());
    report.warnings.extend(sheet_warnings(file, sheet));
    let key = |it: &Item| match &it.origin {
        Some(Origin { file: f, stream, index }) if f == file => Some((stream.clone(), *index as usize)),
        _ => None,
    };
    let old: BTreeMap<(String, usize), &Item> = reference.items.iter().filter_map(|it| Some((key(it)?, &**it))).collect();
    let refs: Vec<(usize, &Item)> = old.iter().filter(|(k, _)| k.0 == "FileHeader").map(|(k, it)| (k.1, *it)).collect();
    let objs = doc.objects();
    let count = objs.len();
    let mut kids: Vec<Vec<usize>> = vec![vec![]; count];
    for (i, r) in objs.iter().enumerate() {
        if let Some(o) = r.owner_index().filter(|&o| o < count) {
            kids[o].push(i);
        }
    }
    let before = doc.header.records.clone();
    let mut seen = BTreeSet::new();
    let mut stuck: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut kept = BTreeSet::new();
    let mut ids = unique_ids(doc);
    ids.extend(whole.ids().iter().cloned());
    let new_system = reference.system_font != sheet.system_font;
    let mut pics = Pictures::default();
    let ends = Ends::new(sheet);
    // New items that nothing on the sheet is like.
    let mut alone = vec![];
    let mut later = Later::default();
    // Records in /Additional name their owners in their own table. One that does not say so would
    // point at a /FileHeader object: leave the numbering be.
    let owned_elsewhere = doc.additional.as_ref().is_some_and(|a| a.records.iter().any(|r| r.owner_index().is_some() && r.get_bool("OWNERINDEXADDITIONALLIST") != Some(true)));
    // Parts with another in their place, by item: each is drawn anew, under the unique id it has,
    // and its records go with the deleted ones.
    let is_replaced = |it: &Item| {
        let k = key(it).filter(|k| k.0 == "FileHeader")?;
        match (&old.get(&k)?.kind, &it.kind) {
            (Kind::Component(a), Kind::Component(b)) => part_edits::replaced(a, b).then_some(k),
            _ => None,
        }
    };
    let mut again: BTreeMap<usize, (String, usize)> = sheet.items.iter().enumerate().filter_map(|(n, it)| Some((n, is_replaced(it)?))).collect();
    // Where none can be drawn, the old part stays whole: it is not to get the new one's value.
    let stays = if owned_elsewhere { std::mem::take(&mut again) } else { BTreeMap::new() };
    // A part drawn anew keeps the id it has here, unless an object of a file has it.
    for (_, it) in sheet.items.iter().enumerate().filter(|(n, i)| i.origin.is_none() || again.contains_key(n)) {
        if let Kind::Component(c) = &it.kind
            && !whole.has(&super::altium_id(&c.unique_id))
        {
            ids.remove(&super::altium_id(&c.unique_id));
        }
    }
    // A part on a board whose part on the sheets is gone still has that one's id: a new part must
    // not get it, or Altium would take the two for one.
    ids.extend(project.boards.iter().flat_map(|b| &b.components).flat_map(|c| c.unique_id.split('\\')).filter(|i| !i.is_empty()).map(str::to_string));
    ids.extend(whole.said.iter().cloned());
    let own = part_edits::own_ids(doc, sheet, &again, &mut ids);
    let settings = super::settings::write(doc, &reference, sheet, &mut ids, &mut kept);
    report.warnings.extend(settings.warnings);
    let mut added = settings.added;
    // What a warning says is not written, for the check at the end.
    let mut left = BTreeSet::new();
    for (n, it) in sheet.items.iter().enumerate() {
        let Some(k) = key(it).filter(|_| !again.contains_key(&n)) else {
            if it.origin.is_none() || again.contains_key(&n) {
                let snapshot = doc.header.records.len();
                match add(doc, &before[1..], &kids, &refs, &it.kind, &mut ids, &format!("{file}/new/{n}"), &project.images, &mut pics, &ends, sheet.imported >= crate::sch::LOOKS_REV) {
                    Ok(()) => {
                        added += doc.header.records.len() - snapshot;
                        // It may be a copy of one with other fonts.
                        if let Err(what) = fonts::write(doc, snapshot - 1, None, &it.kind) {
                            stuck.entry(what).or_default().push(named(it));
                        }
                        if let Kind::Component(c) = &it.kind {
                            // The board links its part by this id, as in a design written from scratch.
                            if own.contains(&n) {
                                doc.header.records[snapshot].set("UNIQUEID", super::altium_id(&c.unique_id));
                            }
                            whole.is_in_file(it.id, &doc.header.records[snapshot]);
                        }
                        match (&it.kind, doc.header.records.last_mut()) {
                            (Kind::Component(c), _) => report.warnings.extend(left_out(file, c, &unwritten(None, c))),
                            // The port it is a copy of may have colours of its own.
                            (Kind::Port(_), Some(r)) => {
                                let copied = crate::sch::port_style(r);
                                port_colours(r, &copied, &it.style);
                            }
                            _ => {}
                        }
                    }
                    Err(what) if UNLIKE.contains(&what) && fits(it) => {
                        doc.header.records.truncate(snapshot);
                        alone.push(n);
                    }
                    Err(what) => {
                        doc.header.records.truncate(snapshot);
                        left.insert(it.id);
                        seen.extend(again.get(&n).cloned());
                        match &it.kind {
                            Kind::Component(c) if again.contains_key(&n) => report.warnings.push(still_the_old(file, c, what)),
                            Kind::Component(c) => report.warnings.push(format!("{file}: new part {} was not written back ({what} are not written to SchDoc yet), though wires drawn to it were: add it in Altium", c.designator)),
                            _ => stuck.entry(what).or_default().push(named(it)),
                        }
                    }
                }
            }
            continue;
        };
        let Some(&was) = old.get(&k) else { continue };
        seen.insert(k.clone());
        if matches!(it.kind, Kind::Component(_) | Kind::SheetSymbol(_)) && k.0 == "FileHeader" {
            whole.is_in_file(it.id, &doc.objects()[k.1]);
        }
        if let Kind::Component(c) = &it.kind && stays.contains_key(&n) {
            report.warnings.push(still_the_old(file, c, "no part can be drawn anew in a sheet whose harness records point at other objects"));
            continue;
        }
        let as_read = if k.0 == "FileHeader" { older::as_imported(was, it, &doc.objects()[k.1], sheet.imported, &mut kept) } else { Ok(None) };
        let was = match &as_read {
            Ok(older) => older.as_ref().unwrap_or(was),
            Err(why) => {
                report.warnings.push(format!("{file}: {why}"));
                continue;
            }
        };
        // An object's own colour, fill and dash are not written to an existing record yet, but a port's colours are.
        if matches!(it.kind, Kind::Port(_)) && k.0 == "FileHeader" && (was.style.dash, was.style.hollow) == (it.style.dash, it.style.hollow) {
            port_colours(&mut doc.objects_mut()[k.1], &was.style, &it.style);
        } else if !same_style(&was.style, it) {
            stuck.entry("colour, fill and line style changes on existing objects").or_default().push(named(it));
        }
        if k.0 == "FileHeader"
            && (new_system || was.kind != it.kind)
            && let Err(what) = fonts::write(doc, k.1, Some(&was.kind), &it.kind)
        {
            stuck.entry(what).or_default().push(named(it));
        }
        if was.kind == it.kind {
            continue;
        }
        if k.0 != "FileHeader" {
            stuck.entry("harness and blanket objects in /Additional").or_default().push(named(it));
            continue;
        }
        if let (Kind::Port(a), Kind::Port(b)) = (&was.kind, &it.kind)
            && (a.width, a.height, a.vertical, a.style, a.align) != (b.width, b.height, b.vertical, b.style, b.align)
        {
            report.warnings.push(format!("{file}: port {} was not written back (size, style or alignment changed on an existing port, which is not written to SchDoc yet; its other edits, such as a rename, were skipped too). Edit them in Altium, or delete the port and place a new one", a.name));
            continue;
        }
        if let (Kind::Component(a), Kind::Component(b)) = (&was.kind, &it.kind) {
            let (left, there) = component(doc, &kids, k.1, a, b, &mut later, &ends);
            report.warnings.extend(left_out(file, b, &unwritten(Some(a), b)));
            if !left.is_empty() {
                let moved = if there { "" } else { ". It was moved, and its wires are written where it now is, so they may no longer meet it: check it in Altium" };
                report.warnings.push(format!("{file}: not all of part {} was written back ({} are not written to SchDoc yet; its other edits were){moved}", b.designator, left.join(", ")));
            }
            continue;
        }
        let snapshot = doc.header.records.clone();
        if let Err(what) = write_item(doc, &kids, k.1, &was.kind, &it.kind, &ends) {
            doc.header.records = snapshot;
            stuck.entry(what).or_default().push(named(it));
        }
    }
    // With the new ones, for the sheets written after this one.
    whole.uses(unique_ids(doc));
    if !alone.is_empty() {
        let snapshot = doc.header.records.clone();
        match whole.append(sheet, &alone, &own, doc, &ids, report) {
            Ok(n) => {
                added += n;
                whole.uses(unique_ids(doc));
                report.warnings.extend(bar_warning(file, alone.iter().map(|&n| &*sheet.items[n])));
                report.warnings.extend(alone.iter().filter_map(|&n| if let Kind::Component(c) = &sheet.items[n].kind { left_out(file, c, &[unwritten(None, c), own_colours(c)].concat()) } else { None }));
            }
            Err(e) => {
                doc.header.records = snapshot;
                left.extend(alone.iter().map(|&n| sheet.items[n].id));
                let (parts, new): (Vec<usize>, Vec<usize>) = alone.iter().partition(|n| again.contains_key(n));
                seen.extend(parts.iter().filter_map(|n| again.get(n).cloned()));
                report.warnings.extend(parts.iter().filter_map(|&n| if let Kind::Component(c) = &sheet.items[n].kind { Some(still_the_old(file, c, &e)) } else { None }));
                if !new.is_empty() {
                    report.warnings.push(format!("{file}: {} new objects were not written: {e}", new.len()));
                }
            }
        }
    }
    let (masks, mut gone): (Vec<usize>, Vec<usize>) = old.iter().filter(|(k, _)| !seen.contains(*k) && k.0 == "FileHeader").map(|(k, _)| k.1).partition(|&i| doc.objects()[i].kind() == Some(T::CompileMask));
    if !masks.is_empty() {
        // A project imported before masks were read has none, and must not wipe Altium's.
        report.warnings.push(format!("{file}: {} compile masks that are not in this project are still in the SchDoc: if you deleted them, delete them in Altium too", masks.len()));
    }
    gone.extend(settings.gone);
    gone.append(&mut later.gone);
    let harness_gone = old.keys().filter(|k| !seen.contains(*k) && k.0 != "FileHeader").count();
    // Kept records sit first, in their old order, whether or not deletions renumbered them.
    let changed_among = |doc: &SchDoc, del: &BTreeSet<usize>| (0..count).filter(|i| !del.contains(i)).enumerate().filter(|&(n, i)| doc.header.records[n + 1] != before[i + 1]).count();
    let mut deleted = 0;
    let mut del = BTreeSet::new();
    if !gone.is_empty() && owned_elsewhere {
        let lost = refs.iter().filter(|(i, _)| gone.contains(i)).map(|(_, it)| named(it));
        stuck.entry("deletions in sheets whose harness records point at other objects").or_default().extend(lost);
    } else {
        del.extend(gone.iter().copied());
        for &g in &gone {
            del.extend(descendants(&kids, g));
        }
        deleted = delete(doc, &kids, &gone);
    }
    let changed = changed_among(doc, &del);
    if owned_elsewhere && !later.is_empty() {
        stuck.entry("added parameters and footprints in sheets whose harness records point at other objects").or_default();
    } else {
        added += later.insert(doc, &del);
    }
    // The header counts the objects.
    let now = doc.objects().len();
    if now != count && doc.header.records[0].get_i64("WEIGHT") == Some(count as i64) {
        doc.header.records[0].set("WEIGHT", now.to_string());
    }
    for (map, n) in [(&mut report.changed, changed), (&mut report.added, added), (&mut report.deleted, deleted)] {
        if n > 0 {
            *map.entry("FileHeader".into()).or_default() += n;
        }
    }
    let lies: BTreeMap<(String, usize), usize> = reference.items.iter().enumerate().filter_map(|(n, it)| Some((key(it)?, n))).collect();
    let restacked = super::stacking::changed(&sheet.items, |n, it| key(it).filter(|_| !again.contains_key(&n)).and_then(|k| lies.get(&k).copied()));
    if !restacked.is_empty() {
        stuck.entry("changes to what is drawn over what").or_default().extend(restacked);
    }
    report.warnings.extend(older::warning(file, &kept));
    for (what, objects) in stuck {
        report.warnings.push(not_written(file, what, objects));
    }
    if harness_gone > 0 {
        report.warnings.push(format!("{file}: {harness_gone} deleted harness or blanket objects are still in the SchDoc"));
    }
    // A new picture is put in with the rest of the file.
    left.extend(sheet.items.iter().filter(|i| i.origin.is_none() && matches!(i.kind, Kind::Image(_))).map(|i| i.id));
    let now = crate::sch::sheet(&mut imported.clone(), doc, file, &mut vec![]);
    super::net::sheet(sheet, &now, |i| old.get(&key(i)?).copied(), &left, report);
    if pics.blocks.is_empty() {
        return None;
    }
    match super::new::storage_stream(doc.compound.stream("/Storage"), &pics.blocks) {
        Ok(data) => Some(data),
        Err(e) => {
            report.warnings.push(format!("{file}: new pictures were not written: {e}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::{Placement, pt};

    #[test]
    fn nanometres_round_trip_through_altium_units() {
        assert_eq!(e5(254), 1000);
        assert_eq!(e5(2_540_000), 10_000_000);
        assert_eq!(e5(-254), -1000);
        let mut r = Record::new_text(vec![("RECORD".into(), b"29".to_vec()), ("LOCATION.X".into(), b"100".to_vec()), ("LOCATION.Y".into(), b"50".to_vec())]);
        move_at(&mut r, pt(2_540_000 / 4, -2_540_000));
        assert_eq!(r.location(), Some((102_500_000, 40_000_000)));
        assert_eq!(r.get_str("LOCATION.X_FRAC").as_deref(), Some("50000"));
        move_at(&mut r, pt(2_540_000 / 4 * 3, 0));
        assert_eq!(r.get("LOCATION.X_FRAC"), None);
        assert_eq!(r.location(), Some((110_000_000, 40_000_000)));
    }

    #[test]
    fn moving_a_line_adds_no_points_its_count_only_claims() {
        let mut r = Record::from_payload(0, b"|RECORD=6|LOCATIONCOUNT=500|X1=1|Y1=2|X2=3|Y2=4\0".to_vec());
        move_all(&mut r, pt(2_540_000, 0));
        assert_eq!((r.get("X500"), r.vertices()[1]), (None, (13_000_000, 4_000_000)));
    }

    #[test]
    fn an_outline_of_more_than_fifty_points_moves_and_turns_as_a_whole() {
        let xy = |e: &str, i: i64| format!("|{e}X{i}={i}|{e}Y{i}={}", 2 * i);
        let s = (1..=50).map(|i| xy("", i)).collect::<String>() + "|EXTRALOCATIONCOUNT=2" + &xy("E", 51) + &xy("E", 52);
        let mut r = Record::from_payload(0, format!("|RECORD=7|LOCATIONCOUNT=50{s}\0").into_bytes());
        move_all(&mut r, pt(2_540_000, 0));
        assert_eq!(r.vertices(), (1..=52).map(|i| ((i + 10) * 1_000_000, 2 * i * 1_000_000)).collect::<Vec<_>>());
        let frame = |q| Frame { at: pt(0, 0), q, mirror: false };
        place(&mut r, &frame(0), &frame(1), &Ends::default());
        assert_eq!(r.vertices(), (1..=52).map(|i| (-2 * i * 1_000_000, (i + 10) * 1_000_000)).collect::<Vec<_>>());
    }

    #[test]
    fn part_frames_match_the_model_placement() {
        for (q, mirror) in [(0, false), (1, false), (2, true), (3, true)] {
            let f = Frame { at: pt(5, 7), q, mirror };
            let pl = Placement { at: pt(5, 7), rotation: q as f64 * 90.0, mirror };
            let p = f.apply(pt(3, 1));
            assert_eq!(p, pl.apply(pt(3, 1)));
            assert_eq!(f.unapply(p), pt(3, 1));
            assert!((norm(f.sheet_angle(f.to_frame(30.0))) - 30.0).abs() < 1e-9);
        }
    }

    #[test]
    fn a_size_not_set_is_the_usual_one() {
        assert!(same_size(0, coppercraft_model::sch_look::TEXT_H) && same_size(0, 1_778_000) && same_size(2_540_000, 2_600_000));
        assert!(!same_size(0, 2_540_000) && !same_size(2_540_000, 2_794_000));
    }

    #[test]
    fn a_look_left_open_is_the_one_an_export_writes() {
        use coppercraft_model::sch::Style;
        let usual = Some(crate::sch::rgb(super::super::new::LINE));
        let item = |color| Item { id: coppercraft_model::Id(1), origin: None, kind: Kind::Shape(Shape::Rect { a: pt(0, 0), b: pt(1, 1), filled: false, width: 0 }), style: Style { color, ..Default::default() } };
        let was = |color| Style { color, ..Default::default() };
        assert!(same_style(&was(usual), &item(None)) && same_style(&was(None), &item(None)));
        assert!(!same_style(&was(usual), &item(Some(0xFF_0000))) && !same_style(&was(Some(0xFF_0000)), &item(None)));
    }

    #[test]
    fn deleting_renumbers_owners() {
        let rec = |kind: &str, owner: Option<usize>| {
            let mut f = vec![("RECORD".to_string(), kind.as_bytes().to_vec())];
            f.extend(owner.map(|o| ("OWNERINDEX".to_string(), o.to_string().into_bytes())));
            Record::new_text(f)
        };
        let mut doc = SchDoc { compound: Default::default(), header: Default::default(), additional: None };
        doc.header.records = vec![rec("0", None), rec("27", None), rec("1", None), rec("2", Some(1)), rec("27", None), rec("1", None), rec("2", Some(4))];
        let kids = vec![vec![], vec![2], vec![], vec![], vec![5], vec![]];
        assert_eq!(delete(&mut doc, &kids, &[0, 1]), 3);
        let owners: Vec<Option<usize>> = doc.objects().iter().map(Record::owner_index).collect();
        assert_eq!(owners, vec![None, None, Some(1)]);
    }
}
