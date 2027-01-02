//! The symbol and footprint editor: open a part as a working copy, change its pins, graphics and
//! pads, and save it back to a .cclib. Every edit marks the part Unverified, because what was
//! checked against the datasheet is no longer what is in the file.

mod symbol;
mod footprint;

use super::{Len, P};
use crate::{Command, Error, Result, Session, params, params_part};
use coppercraft_model::geom::{Arc, Coord, Point, Rect, mm, pt};
use coppercraft_model::{Id, Param, pcb, sch};
use coppercraft_parts::Part;
use serde::Deserialize;
use serde_json::{Value, json};
pub(super) use symbol::pin_row;

pub fn all() -> Vec<&'static Command> {
    let mut v: Vec<&'static Command> = vec![&PART_NEW, &PART_OPEN, &PART_CLOSE, &PART_GET, &PART_SET, &PART_SAVE, &PART_COMPARE_LAND_PATTERN, &PART_PARAM_SET, &PART_PARAM_REMOVE];
    v.extend(symbol::all());
    v.extend(footprint::all());
    v
}

/// Check a part id is usable: not empty, without slashes or quotes, and not a footprint.
pub(super) fn check_id(id: &str) -> Result<()> {
    if id.trim().is_empty() || id.contains(['/', '\\', '"']) || super::footprint::is_footprint(id) {
        return Err(Error::Refused("give the part a name without slashes or quotes (or a `footprint:` in front), such as \"MY-SENSOR\"".into()));
    }
    Ok(())
}

/// The id a built-in part's editable copy gets: `<id>-EDIT`, with slashes or quotes as `-`.
fn edit_copy_id(id: &str) -> String {
    format!("{id}-EDIT").replace(['/', '\\', '"'], "-")
}

/// The open part `id` (part.open or part.new first).
pub fn open_part<'a>(s: &'a mut Session, id: &str) -> Result<&'a mut Part> {
    let names = s.editing.iter().map(|p| p.id.clone()).collect::<Vec<_>>().join(", ");
    s.editing.iter_mut().find(|p| p.id.eq_ignore_ascii_case(id)).ok_or_else(|| {
        Error::Refused(if names.is_empty() { format!("part `{id}` is not open (part.open {{\"part\": \"{id}\"}} first)") } else { format!("part `{id}` is not open; open parts: {names}") })
    })
}

/// The open part, marked Unverified: an edited symbol or footprint has not been checked.
pub(super) fn edit<'a>(s: &'a mut Session, id: &str) -> Result<&'a mut Part> {
    let p = open_part(s, id)?;
    p.verified = None;
    p.checked_against.clear();
    Ok(p)
}

/// The open part, to draw its footprint. A part with none yet starts its own here, named after the
/// part, with a number added when another footprint has that name: sharing it would change that one.
pub(super) fn draw<'a>(s: &'a mut Session, id: &str) -> Result<&'a mut Part> {
    let p = open_part(s, id)?;
    if p.footprint.name.trim().is_empty() {
        let id = p.id.clone();
        let taken = |n: &str| s.library.parts.iter().chain(s.editing.iter().filter(|q| q.id != id)).any(|q| q.footprint.name.eq_ignore_ascii_case(n));
        let name = std::iter::once(id.clone()).chain((2..).map(|k| format!("{id}-{k}"))).find(|n| !taken(n)).expect("a free name");
        open_part(s, &id)?.footprint.name = name;
    }
    edit(s, id)
}

/// Run `f` on unit `unit` (from 1; 1 for an ordinary part) of an open part's symbol. `symbol` is
/// kept equal to the first unit, as the .cclib format and placing expect.
pub(super) fn on_unit<T>(p: &mut Part, unit: Option<u32>, f: impl FnOnce(&mut sch::Symbol) -> Result<T>) -> Result<T> {
    let n = unit.unwrap_or(1);
    let count = p.unit_count();
    if n == 0 || n > count {
        return Err(Error::Refused(format!("`{}` has {count} unit{} (1 to {count}); add one with part.unit.add", p.id, if count == 1 { "" } else { "s" })));
    }
    if p.units.is_empty() {
        return f(&mut p.symbol);
    }
    let out = f(&mut p.units[n as usize - 1])?;
    p.symbol = p.units[0].clone();
    Ok(out)
}

/// Keep `symbol` equal to the first unit after editing the units.
fn sync(p: &mut Part) {
    if let Some(u) = p.units.first() {
        p.symbol = u.clone();
    }
}

/// A pin side as the angle from the body out to the pin's end: left 180, right 0, top 90, bottom 270.
fn side_angle(side: &str) -> Result<f64> {
    Ok(match side.to_ascii_lowercase().as_str() {
        "left" | "l" | "west" => 180.0,
        "right" | "r" | "east" => 0.0,
        "top" | "up" | "t" | "north" => 90.0,
        "bottom" | "down" | "b" | "south" => 270.0,
        s => return Err(Error::Refused(format!("`{s}` is not a side (use left, right, top or bottom)"))),
    })
}

fn pin_type(t: &str) -> Result<sch::PinType> {
    coppercraft_parts::pintable::pin_type(t).map_err(Error::Refused)
}

fn pad_shape(s: &str) -> Result<pcb::PadShape> {
    Ok(match s.to_ascii_lowercase().as_str() {
        "rect" | "rectangle" | "square" => pcb::PadShape::Rect,
        "round" | "circle" | "oval" => pcb::PadShape::Round,
        "octagon" => pcb::PadShape::Octagon,
        "roundrect" | "rounded" => pcb::PadShape::RoundRect(25),
        s => return Err(Error::Refused(format!("`{s}` is not a pad shape (use rect, round, roundrect or octagon)"))),
    })
}

/// A footprint pad's layer by name: top or bottom copper for a surface pad. A pad with a hole
/// goes through every layer.
pub(super) fn pad_layer(l: Option<&str>) -> Result<Option<pcb::Layer>> {
    let Some(s) = l else { return Ok(None) };
    let plain = s.to_ascii_lowercase().replace([' ', '_', '-', '.'], "");
    Ok(Some(match plain.as_str() {
        "top" | "toplayer" | "topcopper" | "front" | "f" | "fcu" => pcb::Layer::Copper(0),
        "bottom" | "bottomlayer" | "bottomcopper" | "back" | "b" | "bcu" => pcb::Layer::Copper(1),
        "multilayer" | "multi" => pcb::Layer::MultiLayer,
        _ => return Err(Error::Refused(format!("`{s}` is not a pad layer (use top or bottom; a pad with a hole goes through every layer)"))),
    }))
}

/// A footprint graphics layer by name: silk (the top silkscreen), courtyard (Mechanical 15) and the rest.
pub(super) fn fp_layer(l: &str) -> Result<pcb::Layer> {
    let plain = l.to_ascii_lowercase().replace([' ', '_', '-', '.'], "");
    Ok(match plain.as_str() {
        "silk" | "topsilk" | "topoverlay" | "overlay" | "topsilkscreen" | "silkscreen" | "toplegend" => pcb::Layer::TopOverlay,
        "courtyard" | "mechanical15" | "mech15" => pcb::Layer::COURTYARD,
        "assembly" | "mechanical13" | "mech13" => pcb::Layer::Mechanical(13),
        "top" | "toplayer" | "topcopper" | "front" | "f" | "fcu" | "copper" => pcb::Layer::Copper(0),
        "bottom" | "bottomlayer" | "bottomcopper" | "back" | "b" | "bcu" => pcb::Layer::Copper(1),
        "keepout" | "keepoutlayer" => pcb::Layer::KeepOut,
        "bottomoverlay" | "bottomsilk" | "bottomsilkscreen" | "bottomlegend" => pcb::Layer::BottomOverlay,
        "toppaste" => pcb::Layer::TopPaste,
        "bottompaste" => pcb::Layer::BottomPaste,
        "topsolder" | "topmask" | "topsoldermask" => pcb::Layer::TopSolder,
        "bottomsolder" | "bottommask" | "bottomsoldermask" => pcb::Layer::BottomSolder,
        "drillguide" => pcb::Layer::DrillGuide,
        "drilldrawing" => pcb::Layer::DrillDrawing,
        "multilayer" | "multi" => pcb::Layer::MultiLayer,
        l if let Some(n) = l.strip_prefix("mechanical").or_else(|| l.strip_prefix("mech")).and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=32).contains(n)) => pcb::Layer::Mechanical(n),
        l if let Some(n) = l.strip_prefix("copper").or_else(|| l.strip_prefix("layer")).and_then(|n| n.parse::<u8>().ok()) => pcb::Layer::Copper(n),
        l if let Some(n) = l.strip_prefix("plane").and_then(|n| n.parse::<u8>().ok()) => pcb::Layer::Plane(n),
        l => return Err(Error::Refused(format!("`{l}` is not a footprint layer (use silk, bottom silk, courtyard, assembly, mechanical1 to mechanical32, top, bottom, top_paste, bottom_paste, top_solder, bottom_solder, drill_guide, drill_drawing, keepout or multilayer)"))),
    })
}

/// The full turn, the default end angle of an arc or circle.
pub(super) fn full() -> f64 {
    360.0
}

/// Two different points `a` and `b` for a shape named `what`.
pub(super) fn ends(a: Option<P>, b: Option<P>, what: &str) -> Result<(Point, Point)> {
    match (a, b) {
        (Some(x), Some(y)) if x.pt() != y.pt() => Ok((x.pt(), y.pt())),
        _ => Err(Error::Refused(format!("a {what} needs two different points `a` and `b`"))),
    }
}

pub(super) fn next_item_id(f: &pcb::Footprint) -> u64 {
    f.items.iter().map(|i| i.id.0).max().unwrap_or(0) + 1
}

/// Whether a part has nothing in it yet: no pins, symbol graphics, footprint or 3D body.
fn empty(p: &Part) -> bool {
    p.pins().next().is_none()
        && p.symbol.shapes.is_empty()
        && p.units.iter().all(|u| u.shapes.is_empty())
        && p.footprint.name.is_empty()
        && p.footprint.items.is_empty()
        && p.footprint.bodies.is_empty()
        && p.model3d.trim().is_empty()
}

/// Pins with no pad of the same number and named pads with no pin, and the warning that names
/// them (None when they match, or when the part has no pads yet).
fn pin_pad_mismatch(p: &Part) -> (Vec<String>, Vec<String>, Option<String>) {
    let has_pads = !p.footprint.pad_names().is_empty();
    let (pins, names) = p.footprint.unpaired(p.pins().map(|x| x.number.as_str()));
    let order = |v: &mut Vec<String>| v.sort_by_key(|n| (n.parse::<u64>().unwrap_or(u64::MAX), n.clone()));
    let mut no_pad: Vec<String> = pins.into_iter().map(str::to_string).collect();
    let mut no_pin: Vec<String> = names.into_iter().map(str::to_string).collect();
    order(&mut no_pad);
    order(&mut no_pin);
    let mut said = vec![];
    if !no_pad.is_empty() {
        said.push(format!("pins with no pad: {} (the board has nothing to route them to)", no_pad.join(", ")));
    }
    if !no_pin.is_empty() {
        said.push(format!("pads with no pin: {} (they stay unconnected; renumber the pin or the pad so they match)", no_pin.join(", ")));
    }
    let warning = (!said.is_empty() && has_pads).then(|| said.join("; "));
    (no_pad, no_pin, warning)
}

pub(super) fn pads(f: &pcb::Footprint) -> impl Iterator<Item = &pcb::Pad> {
    f.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p) } else { None })
}

/// The next number after the highest numeric one (pins or pads), as Altium's auto-increment.
pub(super) fn next_number<'a>(names: impl Iterator<Item = &'a str>) -> String {
    next_number_by(names, 1)
}

/// Like [`next_number`] but `step` further on (Altium's Secondary increment); a negative step counts
/// down from the lowest number instead, and never goes below 0.
fn next_number_by<'a>(names: impl Iterator<Item = &'a str>, step: i64) -> String {
    let numbers: Vec<i128> = names.filter_map(|n| n.parse::<i128>().ok()).collect();
    let from = if step < 0 { numbers.iter().min() } else { numbers.iter().max() };
    let next = if numbers.is_empty() { i128::from(step).abs().max(1) } else { from.copied().unwrap_or(0) + i128::from(step) };
    next.max(0).to_string()
}

/// A pad as drawn. Whether its hole fits is for [`Stack::apply`], which knows the slot and the plating.
fn make_pad(name: String, at: Point, size: Point, shape: Option<&str>, hole: Option<Coord>, angle: f64) -> Result<pcb::Pad> {
    if size.x <= 0 || size.y <= 0 {
        return Err(Error::Refused("pad size must be more than 0 both ways, such as [\"1mm\", \"1.5mm\"]".into()));
    }
    if let Some(h) = hole && h < 0 {
        return Err(Error::Refused(format!("a hole ({:.3} mm) must be more than 0; leave `hole` out or give 0 for a surface pad", h as f64 / 1e6)));
    }
    let hole = hole.filter(|h| *h > 0);
    let shape = match shape {
        Some(s) => pad_shape(s)?,
        None if hole.is_some() => pcb::PadShape::Round,
        None => pcb::PadShape::RoundRect(25),
    };
    Ok(pcb::Pad {
        name,
        at,
        angle,
        layer: if hole.is_some() { pcb::Layer::MultiLayer } else { pcb::Layer::Copper(0) },
        shape,
        size,
        bottom: None,
        mid: None,
        expansion: Default::default(),
        hole: hole.map(|d| pcb::Hole { diameter: d, slot: None, plated: true }),
        net: None,
    })
}

/// A pad's stack beyond its size and hole, as Altium's Pad properties: mask and paste
/// expansions, a slot, the rounded rectangle's corner, plating and a different size on the inner
/// layers and the bottom side (Altium's Top-Middle-Bottom stack).
#[derive(Deserialize, Default)]
struct Stack { mask: Option<Exp>, paste: Option<Exp>, slot: Option<Len>, corner: Option<u8>, plated: Option<bool>, mid_size: Option<P>, mid_shape: Option<String>, bottom_size: Option<P>, bottom_shape: Option<String> }

/// An expansion: a length (negative shrinks), or "rule" to follow the board's rules.
#[derive(Deserialize, Clone)]
#[serde(untagged)]
enum Exp { L(Len), S(String) }

impl Exp {
    fn get(&self, what: &str) -> Result<Option<Coord>> {
        match self {
            Exp::L(l) => Ok(Some(l.0)),
            Exp::S(s) if matches!(s.to_ascii_lowercase().as_str(), "rule" | "rules" | "auto" | "default") => Ok(None),
            Exp::S(s) => Err(Error::Refused(format!("`{s}` is not a {what} expansion: give a length such as \"0.05mm\" (negative shrinks it), or \"rule\" to follow the board rules"))),
        }
    }
}

impl Stack {
    /// Set the given fields on `pad` (`shape` is the one the caller asked for, if any), then check
    /// that the whole stack still fits together.
    fn apply(&self, pad: &mut pcb::Pad, shape: Option<&str>) -> Result<()> {
        if let Some(m) = &self.mask {
            pad.expansion.mask = m.get("solder mask")?;
        }
        if let Some(m) = &self.paste {
            pad.expansion.paste = m.get("paste")?;
        }
        if let Some(c) = self.corner {
            if c > 100 {
                return Err(Error::Refused(format!("a {c}% corner is more than round: give `corner` from 0 (square) to 100 (fully round ends)")));
            }
            if let Some(s) = shape && !matches!(pad_shape(s)?, pcb::PadShape::RoundRect(_)) {
                return Err(Error::Refused(format!("`corner` rounds a roundrect pad, not a {s} one: give `shape` \"roundrect\" or leave out `corner`")));
            }
            pad.shape = pcb::PadShape::RoundRect(c);
        }
        let name = pad.name.clone();
        let th = |what: &str| Error::Refused(format!("pad {name} has no hole, so it has no {what}: give it a `hole` first"));
        if let Some(pl) = self.plated {
            pad.hole.as_mut().ok_or_else(|| th("plating"))?.plated = pl;
        }
        if let Some(l) = self.slot {
            let h = pad.hole.as_mut().ok_or_else(|| th("slot"))?;
            h.slot = match l.0 {
                l if l <= 0 => None,
                l if l <= h.diameter => return Err(Error::Refused(format!("a slot must be longer than its {:.2} mm hole; give a longer `slot`, or 0 for a round hole", h.diameter as f64 / 1e6))),
                l => Some(l),
            };
        }
        // The inner layers and the bottom side: their own size and shape, or [0, 0] for the top's.
        let top = (pad.shape, pad.size);
        for (what, size, shape, side) in [("inner layers", self.mid_size, &self.mid_shape, &mut pad.mid), ("bottom side", self.bottom_size, &self.bottom_shape, &mut pad.bottom)] {
            if size.is_none() && shape.is_none() {
                continue;
            }
            if pad.hole.is_none() {
                return Err(th(what));
            }
            let (now, z) = side.unwrap_or(top);
            let z = size.map_or(z, P::pt);
            *side = if z.x == 0 && z.y == 0 { None } else { Some((shape.as_deref().map_or(Ok(now), pad_shape)?, z)) };
        }
        if let Some(h) = &pad.hole {
            for (side, key, size) in [
                ("", None, pad.size),
                ("inner layers", Some("mid_size"), pad.mid.map_or(pad.size, |(_, z)| z)),
                ("bottom side", Some("bottom_size"), pad.bottom.map_or(pad.size, |(_, z)| z)),
            ] {
                hole_fits(&name, side, key, size, h)?;
            }
        }
        Ok(())
    }
}

/// Check that `h` fits `size` on `side` (empty for the top) of pad `name`: the slot runs along
/// the pad's X axis and the drill across Y, and a plated hole needs a ring.
fn hole_fits(name: &str, side: &str, key: Option<&str>, size: Point, h: &pcb::Hole) -> Result<()> {
    let slot = coppercraft_shapes::slot_length(h);
    let slotted = slot > h.diameter;
    let what = if side.is_empty() { format!("pad {name}") } else { format!("pad {name}'s {side}") };
    let need = if side.is_empty() { String::new() } else { " must be bigger than its hole".into() };
    if slot > size.x || (h.plated && slot == size.x) {
        let ring = if h.plated && slot == size.x { " (a plated hole needs a ring)" } else { "" };
        let (thing, about) = if slotted { ("slot", "the slot runs along the pad's X axis") } else { ("hole", "the round hole must fit both ways") };
        let fix = match (key, slotted) {
            (Some(k), true) => format!("give a larger `{k}`, or [0, 0] for the same as the top, or a shorter `slot`"),
            (Some(k), false) => format!("give a larger `{k}`, or [0, 0] for the same as the top, or a smaller `hole`"),
            (None, true) => "make the pad wider (X) or the slot shorter".into(),
            (None, false) => "make the pad wider (X) or the hole smaller".into(),
        };
        return Err(Error::Refused(format!("{what}{need}: a {:.2} mm {thing} does not fit across its {:.2} mm X size{ring} ({about}); {fix}", slot as f64 / 1e6, size.x as f64 / 1e6)));
    }
    if h.diameter > size.y || (h.plated && h.diameter == size.y) {
        let ring = if h.plated && h.diameter == size.y { " (a plated hole needs a ring)" } else { "" };
        let (thing, about) = if slotted { ("drill", "the drill runs across the pad's Y axis") } else { ("hole", "the round hole must fit both ways") };
        let fix = match key {
            Some(k) => format!("give a larger `{k}`, or [0, 0] for the same as the top, or a smaller `hole`"),
            None => format!("make the pad taller (Y) or the {} smaller", if slotted { "drill" } else { "hole" }),
        };
        return Err(Error::Refused(format!("{what}{need}: a {:.2} mm {thing} does not fit across its {:.2} mm Y size{ring} ({about}); {fix}", h.diameter as f64 / 1e6, size.y as f64 / 1e6)));
    }
    Ok(())
}

/// A radius as one length (round) or [x, y] (an ellipse, a corner).
#[derive(Deserialize, Clone, Copy)]
#[serde(untagged)]
enum Radius {
    One(Len),
    Two(P),
}

impl Radius {
    /// The radius as [x, y]; both must be more than 0.
    fn xy(self, what: &str) -> Result<Point> {
        let r = match self {
            Radius::One(l) => pt(l.0, l.0),
            Radius::Two(p) => p.pt(),
        };
        if r.x <= 0 || r.y <= 0 {
            return Err(Error::Refused(format!("`{what}` must be more than 0, such as \"50mil\" or [\"80mil\", \"40mil\"]")));
        }
        Ok(r)
    }
}

pub(super) fn summary(p: &Part) -> Value {
    json!({"part": p.id, "pins": p.pins().count(), "units": p.unit_count(), "shapes": p.symbol.shapes.len(), "pads": pads(&p.footprint).count(), "footprint": p.footprint.name, "verified": p.trust().label()})
}

cmd!(PART_NEW, "part.new", "New Component", "Start a new, empty part in the symbol and footprint editor. It has no footprint. Add pins (part.pin.add) and body graphics (part.shape.add), then choose a footprint from the library (part.footprint.use), generate one from the datasheet (part.footprint.generate) or draw one (part.pad.add, part.pad.array), then part.save. A part with no pins (a screw, spacer, heat sink, logo or fiducial) can be saved once it has a symbol drawing, a footprint or a 3D body. It can be saved and placed without a footprint; Update PCB leaves it off the board until it has one.", edits: true,
    example: json!({"id": "MY-SENSOR", "prefix": "U", "description": "Humidity sensor"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { id: String, #[serde(default)] prefix: Option<String>, #[serde(default)] description: String, #[serde(default)] mpn: String }
        let a: A = params("part.new", v)?;
        let id = a.id.trim().to_string();
        check_id(&id)?;
        if s.editing.iter().any(|p| p.id.eq_ignore_ascii_case(&id)) || s.library.get(&id).is_some() {
            return Err(Error::Refused(format!("a part `{id}` already exists; part.open it to edit it, or choose another id")));
        }
        let part = Part {
            id,
            mpn: a.mpn,
            prefix: a.prefix.unwrap_or_else(|| "U".into()),
            description: a.description,
            ..Default::default()
        };
        let out = summary(&part);
        s.editing.push(part);
        Ok(out)
    });

cmd!(PART_OPEN, "part.open", "Edit Component", "Open a part in the symbol and footprint editor: a library part by id (`part`), or a part inside a .cclib file (`path`, with `part` naming it unless the file holds one). A built-in part opens as an editable copy named `as` (without slashes or quotes; default <id>-EDIT, with any slash in <id> as -), since built-ins cannot change; when <id>-EDIT was saved before, that copy opens in place (`existing_copy_of`), so its edits are kept. A project part is edited in place. Nothing changes until part.save.", edits: true,
    example: json!({"part": "RES-0603", "as": "RES-0603-WIDE"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: Option<String>, path: Option<std::path::PathBuf>, #[serde(rename = "as")] new_id: Option<String> }
        let a: A = params("part.open", v)?;
        let builtin = |s: &Session, id: &String| !s.project_parts.contains(id) && !s.pinned.contains_key(id);
        // A built-in already edited: its saved copy, not a fresh one whose save would replace it.
        let edited = a.part.as_deref().filter(|_| a.path.is_none() && a.new_id.is_none()).and_then(|id| s.library.get(id)).filter(|p| builtin(s, &p.id))
            .and_then(|p| {
                let copy = s.library.get(&edit_copy_id(&p.id)).or_else(|| s.library.get(&format!("{}-EDIT", p.id)))?;
                Some((p.id.clone(), copy.id.clone()))
            });
        let mut part = match (&a.part, &a.path) {
            (id, Some(path)) => {
                let mut all = coppercraft_parts::cclib::load(path).map_err(|e| Error::Refused(format!("cannot read {}: {e}", path.display())))?;
                let at = match id {
                    Some(id) => all.iter().position(|p| p.id.eq_ignore_ascii_case(id)).ok_or_else(|| Error::Refused(format!("{} has no part `{id}` (it has: {})", path.display(), all.iter().map(|p| p.id.as_str()).collect::<Vec<_>>().join(", "))))?,
                    None if all.len() == 1 => 0,
                    None if all.is_empty() => return Err(Error::Refused(format!("{} holds no parts", path.display()))),
                    None => return Err(Error::Refused(format!("{} holds {} parts; say which with `part` ({})", path.display(), all.len(), all.iter().take(8).map(|p| p.id.as_str()).collect::<Vec<_>>().join(", ")))),
                };
                all.swap_remove(at)
            }
            (Some(id), None) => s.library.get(edited.as_ref().map_or(id, |e| &e.1)).cloned().ok_or_else(|| Error::Refused(format!("no part `{id}` in the library (try library.search)")))?,
            (None, None) => return Err(Error::Refused("give `part` (a library id) or `path` (a .cclib file)".into())),
        };
        let pinned = (a.path.is_none() && !s.project_parts.contains(&part.id)).then(|| s.pinned.get(&part.id).cloned()).flatten();
        let builtin = a.path.is_none() && edited.is_none() && builtin(s, &part.id);
        let new_id = a.new_id.as_deref().map(str::trim).map(str::to_string).or_else(|| builtin.then(|| edit_copy_id(&part.id)));
        if let Some(id) = &new_id {
            check_id(id)?;
            if a.new_id.is_some() && s.library.get(id).is_some() {
                return Err(Error::Refused(format!("the library already has `{id}`; pick another `as`")));
            }
        }
        if let Some(path) = &a.path {
            s.record_part_file(&part.id, path);
        }
        if let Some((_, file)) = &pinned {
            s.record_part_file(&part.id, file);
        }
        if let Some(id) = new_id {
            if builtin {
                s.copied_from.insert(id.clone(), part.id.clone());
            } else if a.path.is_none() {
                // The copy goes into the project's own library.
                super::part_3d::whole_model_paths(s, &mut part, s.project_lib_path());
            }
            part.id = id;
        }
        if let Some(open) = s.editing.iter().find(|p| p.id.eq_ignore_ascii_case(&part.id)) {
            return Ok(json!({"part": open.id, "already_open": true}));
        }
        if let Some(path) = &a.path {
            s.record_part_file(&part.id, path);
        }
        let mut out = summary(&part);
        out["copy"] = json!(builtin);
        if let Some((from, id)) = edited {
            out["note"] = json!(format!("{from} is a built-in part and the library already has your edited copy {id}, so that copy is open; give `as` to start another"));
            out["existing_copy_of"] = json!(from);
        }
        part.rekey();
        s.record_saved_part(&part);
        s.editing.push(part);
        Ok(out)
    });

cmd!(PART_CLOSE, "part.close", "Close Component", "Close a part in the editor without saving it (part.save first to keep the changes).", edits: true,
    example: json!({"part": "RES-0603-WIDE"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String }
        let a: A = params("part.close", v)?;
        let id = open_part(s, &a.part)?.id.clone();
        s.editing.retain(|p| p.id != id);
        crate::autosave::parts_changed(s);
        Ok(json!({"closed": id}))
    });

cmd!(PART_GET, "part.get", "Component Details", "An open part as JSON: its pins, symbol shapes, pads and footprint items with their ids, to refer to in part.pin.set, part.pad.set and part.item.remove.", edits: false, effect: Reads,
    example: json!({"part": "RES-0603-WIDE"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String }
        let a: A = params("part.get", v)?;
        let p = open_part(s, &a.part)?;
        Ok(serde_json::to_value(&*p).unwrap_or_default())
    });

cmd!(PART_SET, "part.set", "Component Properties", "Change an open part's fields: `id` (renames it; its own id is allowed), `prefix` (R, C, U), `value`, `mpn`, `manufacturer`, `description`, `datasheet`, `footprint` (a new name for this part's footprint, which then is its own copy; footprint.rename renames the one in the library for every part). Only the fields you give change.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "description": "Resistor, 0603, wide pads", "value": "10k"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, id: Option<String>, prefix: Option<String>, value: Option<String>, mpn: Option<String>, manufacturer: Option<String>, description: Option<String>, datasheet: Option<String>, footprint: Option<String> }
        let a: A = params("part.set", v)?;
        super::footprint::needs_part(&a.part)?;
        let current = open_part(s, &a.part)?.id.clone();
        let new_id = a.id.as_deref().map(|id| id.trim().to_string());
        if let Some(id) = &new_id {
            check_id(id)?;
            if !id.eq_ignore_ascii_case(&current)
                && (s.library.get(id).is_some() || s.editing.iter().any(|p| p.id.eq_ignore_ascii_case(id) && !p.id.eq_ignore_ascii_case(&current)))
            {
                return Err(Error::Refused(format!("a part `{id}` already exists; choose another id")));
            }
        }
        if let Some(name) = &a.footprint {
            let p = open_part(s, &a.part)?;
            if p.symbol_only() {
                return Err(Error::Refused(format!("`{}` has no footprint to rename: choose one with part.footprint.use {{\"part\": \"{}\", \"from\": a footprint or part from library.search}}, generate one with part.footprint.generate, or draw one with part.pad.add", p.id, p.id)));
            }
            if name.trim().is_empty() {
                return Err(Error::Refused(format!("give `{}`'s footprint a name; it is {} now", p.id, p.footprint.name)));
            }
        }
        let p = edit(s, &a.part)?;
        for (f, v) in [(&mut p.prefix, a.prefix), (&mut p.mpn, a.mpn), (&mut p.manufacturer, a.manufacturer), (&mut p.description, a.description), (&mut p.datasheet, a.datasheet), (&mut p.footprint.name, a.footprint)] {
            if let Some(v) = v {
                *f = v;
            }
        }
        if let Some(v) = a.value {
            match p.params.iter_mut().find(|q| q.name.eq_ignore_ascii_case("Value")) {
                Some(q) => q.value = v,
                None => p.params.push(Param { name: "Value".into(), value: v }),
            }
        }
        if let Some(id) = new_id {
            let old = std::mem::replace(&mut p.id, id.clone());
            let out = summary(p);
            if old != id {
                if let Some(f) = s.part_files.remove(&old) { s.part_files.insert(id.clone(), f); }
                if let Some(from) = s.copied_from.remove(&old) { s.copied_from.insert(id, from); }
            }
            return Ok(out);
        }
        Ok(summary(p))
    });

/// Parameter names that are fields of the part itself: setting one sets the field, so the part
/// has one MPN, not a field and a parameter that disagree.
fn field_of<'a>(p: &'a mut Part, name: &str) -> Option<&'a mut String> {
    match name.to_ascii_lowercase().replace([' ', '_'], "").as_str() {
        "mpn" | "manufacturerpartnumber" => Some(&mut p.mpn),
        "manufacturer" => Some(&mut p.manufacturer),
        _ => None,
    }
}

fn params_json(p: &Part) -> Value {
    json!(p.params.iter().map(|q| json!({"name": q.name, "value": q.value})).collect::<Vec<_>>())
}

cmd!(PART_PARAM_SET, "part.param.set", "Component Parameter", "Set a parameter on an open part, as the component Parameters list does: `name` and `value` (\"Tolerance\": \"1%\", \"Voltage\": \"50V\", \"Package\": \"0603\"), or `params` as an object of several. Placed copies of the part carry its parameters. A name that is a field of the part (MPN, Manufacturer) sets that field, so the part keeps one MPN; changing one of those turns the part Unverified. An existing name (any case) changes in place; an empty `value` is allowed and keeps the name. part.get lists them, part.param.remove removes one.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "name": "Tolerance", "value": "1%"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, name: Option<String>, value: Option<String>, params: Option<std::collections::BTreeMap<String, String>> }
        let a: A = params("part.param.set", v)?;
        super::footprint::needs_part(&a.part)?;
        let mut pairs: Vec<(String, String)> = a.params.unwrap_or_default().into_iter().collect();
        match (a.name, a.value) {
            (Some(n), Some(v)) => pairs.push((n, v)),
            (None, None) => {}
            _ => return Err(Error::Refused("give both `name` and `value`, or `params` as an object of name: value".into())),
        }
        if pairs.is_empty() {
            return Err(Error::Refused("nothing to set: give `name` and `value`, or `params` as an object of name: value".into()));
        }
        if let Some((n, _)) = pairs.iter().find(|(n, _)| n.trim().is_empty()) {
            return Err(Error::Refused(format!("a parameter needs a name (got \"{n}\")")));
        }
        let p = open_part(s, &a.part)?;
        let mut changed_field = false;
        for (name, value) in pairs {
            let name = name.trim().to_string();
            if let Some(f) = field_of(p, &name) {
                *f = value;
                changed_field = true;
            } else {
                match p.params.iter_mut().find(|q| q.name.eq_ignore_ascii_case(&name)) {
                    Some(q) => q.value = value,
                    None => p.params.push(Param { name, value }),
                }
            }
        }
        if changed_field {
            p.verified = None;
            p.checked_against.clear();
        }
        let mut out = summary(p);
        out["params"] = params_json(p);
        Ok(out)
    });

cmd!(PART_PARAM_REMOVE, "part.param.remove", "Remove Component Parameter", "Remove a parameter (`name`, any case) from an open part. Refuses and lists the names the part has when there is no such parameter.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "name": "Tolerance"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, name: String }
        let a: A = params("part.param.remove", v)?;
        let trimmed = a.name.trim();
        super::footprint::needs_part(&a.part)?;
        let p = open_part(s, &a.part)?;
        let found = if let Some(i) = p.params.iter().position(|q| q.name.eq_ignore_ascii_case(&a.name)) {
            Some(i)
        } else if !trimmed.is_empty() {
            p.params.iter().position(|q| q.name.eq_ignore_ascii_case(trimmed))
        } else {
            p.params.iter().position(|q| q.name.trim().is_empty())
        };
        let Some(i) = found else {
            if trimmed.is_empty() {
                return Err(Error::Refused("the parameter needs a `name` (e.g. Tolerance)".into()));
            }
            let names: Vec<&str> = p.params.iter().map(|q| q.name.as_str()).collect();
            return Err(Error::Refused(format!("`{}` has no parameter `{trimmed}`; it has: {}", p.id, if names.is_empty() { "none (add one with part.param.set)".to_string() } else { names.join(", ") })));
        };
        p.params.remove(i);
        let mut out = summary(p);
        out["params"] = params_json(p);
        Ok(out)
    });

cmd!(PART_SAVE, "part.save", "Save Component", "Save an open part into a .cclib library: the file it was opened from, `path` if given, or the project's own library (<project>.cclib). The library then holds the saved version, so the next sch.place.part uses it. Edited parts are saved Unverified. A part with no pins (a screw, spacer, heat sink, logo or fiducial) is saved when it has a symbol drawing, a footprint or a 3D body; one with nothing in it is refused. Its footprint's named pads get a `warning` when the symbol has no pins for them. Other parts in that library naming the same footprint share it, so they take the saved footprint too and turn Unverified (`shared_updated`, open ones included unless their own footprint has edits; part.footprint.users lists them first, and part.footprint.copy keeps the change to this part). A footprint this part no longer uses stays in the library for other parts (`left_in_library`; footprint.delete removes it). Components already placed keep their copy until pcb.tools.update_footprint_from_library. Refuses when saving would give that file a second part with the same MPN (the library would hold one component twice; `allow_duplicate_mpn: true` saves anyway, for variants such as two packages under one MPN). Re-saving a part that already shared its MPN there, and a match in another library, only warn (`duplicate_mpn`).", edits: false, effect: Files,
    example: json!({"part": "RES-0603-WIDE"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, path: Option<std::path::PathBuf>, #[serde(default)] allow_duplicate_mpn: bool }
        let a: A = params("part.save", v)?;
        let mut part = open_part(s, &a.part)?.clone();
        if super::footprint::is_footprint(&part.id) {
            return super::footprint::save(s, &part.id, false);
        }
        if empty(&part) {
            return Err(Error::Refused(format!("{} has nothing in it yet: draw a symbol, add pins or choose a footprint first", part.id)));
        }
        if part.pins().next().is_some() && let Some(n) = part.units.iter().position(|u| u.pins.is_empty()) {
            return Err(Error::Refused(format!("unit {} of `{}` has no pins; add some (part.pin.add with \"unit\": {}) or remove it (part.unit.remove)", n + 1, part.id, n + 1)));
        }
        let (missing, _, mismatch) = pin_pad_mismatch(&part);
        let path = match a.path.or_else(|| s.part_files.get(&part.id).cloned()) {
            Some(p) => p,
            None => s.project_lib_path().ok_or_else(|| Error::Refused("save the project first (project.save {\"path\": \"design.ccprj\"}), or give `path` (a .cclib file); parts are kept in <project>.cclib beside the project".into()))?,
        };
        if path.extension().is_none_or(|e| e != coppercraft_parts::cclib::EXT) {
            return Err(Error::Refused(format!("`path` is a library file ending in .cclib, not {}", path.display())));
        }
        let same_mpn = |q: &Part| !part.mpn.trim().is_empty() && !q.id.eq_ignore_ascii_case(&part.id) && q.mpn.trim().eq_ignore_ascii_case(part.mpn.trim());
        let on_disk = if path.exists() { coppercraft_parts::cclib::load(&path).unwrap_or_default() } else { vec![] };
        let in_file: Vec<String> = on_disk.iter().filter(|q| same_mpn(q)).map(|q| q.id.clone()).collect();
        // A part already in the file under this MPN adds no duplicate when saved again (a library
        // from elsewhere may hold variants): warn then, and refuse only a new one.
        let had_mpn = on_disk.iter().any(|q| q.id.eq_ignore_ascii_case(&part.id) && q.mpn.trim().eq_ignore_ascii_case(part.mpn.trim()));
        if let Some(other) = in_file.first().filter(|_| !a.allow_duplicate_mpn && !had_mpn) {
            return Err(Error::Refused(format!("`{}` and `{other}` in {} both have MPN {}: they are the same component. Place or edit `{other}` instead, give `{}` its own MPN (part.set), or save both anyway with \"allow_duplicate_mpn\": true", part.id, path.display(), part.mpn, part.id)));
        }
        let mut elsewhere: Vec<String> = s.library.parts.iter().filter(|q| same_mpn(q) && !in_file.contains(&q.id)).map(|q| q.id.clone()).collect();
        if had_mpn {
            elsewhere.extend(in_file.iter().cloned());
        }
        let pinned = super::libs::pinned_write_destination(s, &path)?;
        // Going to a library in another folder, it takes its models along.
        let mut leaves = super::part_fp::save_path(s, &part.id).and_then(|f| f.parent().map(std::path::Path::to_path_buf))
            .filter(|dir| path.parent().is_none_or(|to| !coppercraft_engine_core::footprints::same_file(dir, to))).map(|dir| (dir, super::carry::Carry::new(s, &path)));
        if let Some((dir, look)) = &mut leaves {
            coppercraft_parts::whole_paths(dir, part.models_mut());
            look.take(part.models_mut(), false);
        }
        // Parts in the file that name the same footprint share it: they take this copy too.
        let mut shared = super::part_fp::sharing(&path, &part.id, &part.footprint.name);
        shared.retain(|q| q.footprint != part.footprint);
        // Those open with the footprint as the file had it follow; one with its own edits keeps them.
        let follow: Vec<usize> = super::footprint::open_from(s, &path).into_iter().filter(|&i| shared.iter().any(|q| q.id == s.editing[i].id && q.footprint == s.editing[i].footprint)).collect();
        for q in &mut shared {
            q.footprint = part.footprint.clone();
            q.verified = None;
            q.checked_against.clear();
        }
        let (moved, left) = super::footprint::write_part(s, &path, &part, &shared)?;
        if let Some((dir, mut look)) = leaves {
            s.each_open_model(&part.id, |m| {
                coppercraft_parts::whole_paths(&dir, [&mut *m]);
                look.take([m], false);
            });
        }
        if pinned.is_some() || super::libs::is_added_file(s, &path) {
            // Edited in place in an added library or a pinned library's checkout: reload it, and commit there to review the change.
            s.load_project_parts();
        } else {
            let listed: Vec<_> = std::iter::once(&part).chain(shared.iter().filter(|q| s.project_parts.contains(&q.id))).cloned().collect();
            for mut q in listed {
                // From a library the project does not list, its models are elsewhere.
                if let Some(dir) = path.parent().filter(|_| s.project_lib_path().is_some_and(|own| !coppercraft_engine_core::footprints::same_file(&own, &path))) {
                    q.models_mut().for_each(|m| if let Some(now) = moved.paths.get(m) { m.clone_from(now) });
                    coppercraft_parts::whole_paths(dir, q.models_mut());
                }
                let id = q.id.clone();
                s.add_project_part(q);
                s.mark_from_project(&id);
            }
            s.set_project_footprints(&path);
        }
        s.record_part_file(&part.id, &path);
        let mut out = summary(&part);
        out["path"] = json!(path);
        if let Some(lib) = pinned {
            out["library"] = json!(lib);
            out["review"] = json!(format!("git -C {} diff, then commit and push to share the change", path.parent().map(|d| d.display().to_string()).unwrap_or_default()));
        }
        if !shared.is_empty() {
            out["shared_updated"] = json!(shared.iter().map(|q| &q.id).collect::<Vec<_>>());
        }
        if let Some(name) = left {
            out["left_in_library"] = json!(name);
        }
        if !elsewhere.is_empty() {
            out["duplicate_mpn"] = json!(format!("MPN {} is also the MPN of {} in the library; search for it (library.search) before placing, so one component is not two parts", part.mpn, elsewhere.join(", ")));
        }
        if part.symbol_only() {
            out["warning"] = json!(format!("{} has no footprint, so Update PCB leaves it off the board; choose one with part.footprint.use {{\"part\": \"{}\", \"from\": a footprint or part from library.search}}, generate one with part.footprint.generate, or draw one with part.pad.add, then save again", part.id, part.id));
        } else if let Some(w) = mismatch {
            out["warning"] = json!(w);
        } else if !missing.is_empty() {
            out["warning"] = json!(format!("pins with no pad: {} (add pads, or the board will have nothing to route them to)", missing.join(", ")));
        }
        s.record_saved_part(&part);
        for i in super::footprint::open_from(s, &path) {
            if let Some(affected) = shared.iter().find(|q| q.id == s.editing[i].id) {
                s.record_saved_part(affected);
            }
        }
        for i in follow {
            let open = &mut s.editing[i];
            open.footprint = part.footprint.clone();
            open.verified = None;
            open.checked_against.clear();
        }
        s.follow_models(moved);
        crate::autosave::parts_changed(s);
        Ok(out)
    });

/// Save every open part with unsaved edits; returns their ids.
pub fn save_open(s: &mut crate::Session) -> Result<Vec<String>> {
    let ids: Vec<String> = s.unsaved_parts().iter().map(|p| p.id.clone()).collect();
    save_for_tab_close(s, &ids.iter().cloned().collect())?;
    Ok(ids)
}

/// Save the parts selected by the tab close prompt. A symbol-only save must not
/// write an older version of a shared footprint over another selected part.
pub fn save_for_tab_close(s: &mut crate::Session, ids: &std::collections::BTreeSet<String>) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let changes = s.part_changes();
    let identity = |path: &std::path::Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut saves = Vec::new();
    for (i, part) in s.editing.iter().enumerate().filter(|(_, part)| ids.contains(&part.id)) {
        let path = super::part_fp::save_path(s, &part.id).ok_or_else(|| Error::Refused(format!("Save the project before saving {} to its project library", part.id)))?;
        let footprint_changed = changes.get(i).is_some_and(|&(_, footprint)| footprint);
        saves.push((part.clone(), identity(&path), path, footprint_changed));
    }
    for (i, (part, path, _, _)) in saves.iter().enumerate().filter(|(_, (_, _, _, changed))| *changed) {
        if let Some((other, ..)) = saves[i + 1..].iter().find(|(other, other_path, _, changed)| {
            *changed && path == other_path && !part.footprint.name.is_empty()
                && part.footprint.name.eq_ignore_ascii_case(&other.footprint.name) && part.footprint != other.footprint
        }) {
            return Err(Error::Refused(format!("{} and {} have different edits to shared footprint {}. Save one version or rename a footprint first", part.id, other.id, part.footprint.name)));
        }
    }
    saves.sort_by_key(|(_, _, _, changed)| *changed);
    for (part, _, path, _) in saves {
        s.run("part.save", json!({ "part": part.id, "path": path })).map_err(|e| {
            let e = e.to_string();
            Error::Refused(if e.contains(&part.id) { e } else { format!("{}: {e}", part.id) })
        })?;
    }
    Ok(())
}

cmd!(PART_COMPARE_LAND_PATTERN, "part.compare_land_pattern", "Compare Land Pattern", "Check a part's pads against the manufacturer's recommended land pattern recorded with it: opens the part in the footprint editor (a built-in opens as an editable copy), which draws the datasheet pads as outlines over ours, and returns a table of each pad's difference in position and size in mm (ours minus the datasheet's). A person can then judge the footprint against the datasheet page named in `document`. Edit the pads and run it again to see the table change. Nothing is marked verified.", edits: true,
    example: json!({"part": "LM358DR"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String }
        let a: A = params("part.compare_land_pattern", v)?;
        super::footprint::needs_part(&a.part)?;
        let id = match s.editing.iter().find(|p| p.id.eq_ignore_ascii_case(&a.part)) {
            Some(p) => p.id.clone(),
            None => (PART_OPEN.run)(s, json!({"part": a.part}))?["part"].as_str().unwrap_or_default().to_string(),
        };
        let part = open_part(s, &id)?;
        let land = coppercraft_parts::datasheet::recorded_pads(part);
        if land.is_empty() {
            return Err(Error::Refused(format!("`{id}` has no datasheet land pattern recorded (only parts read from a datasheet by the library work have one); draw the pads from the datasheet's land pattern page instead")));
        }
        let src = part.footprint_source.clone().unwrap_or_default();
        let rows = coppercraft_parts::datasheet::rows(&part.footprint, &land);
        let r = |x: f64| (x * 1000.0).round() / 1000.0;
        let worst = rows.iter().map(|x| x.worst()).fold(0.0, f64::max);
        let table: Vec<Value> = rows.iter().map(|x| json!({"pad": x.pad, "dx": r(x.dx), "dy": r(x.dy), "dw": r(x.dw), "dh": r(x.dh), "missing": x.missing})).collect();
        let lines: Vec<String> = rows.iter().map(|x| if x.missing { format!("pad {}: missing from our footprint", x.pad) } else { format!("pad {}: dx {:+.3}  dy {:+.3}  dw {:+.3}  dh {:+.3}", x.pad, x.dx, x.dy, x.dw, x.dh) }).collect();
        Ok(json!({"part": id, "document": src["document"], "revision": src["revision"], "datasheet_dims": src["dims"], "pads": table, "worst_delta_mm": r(worst),
            "within_0.05mm": rows.iter().all(|x| !x.missing && x.worst() <= 0.05 + 1e-9), "table": lines.join("\n")}))
    });

#[cfg(test)]
mod tests;
