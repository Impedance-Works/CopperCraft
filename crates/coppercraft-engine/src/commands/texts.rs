//! Things inside a placed part named by the selection (`Sel::Part`), and the properties of several
//! board texts at once: free strings and the designators and comments of parts.

use super::board::{LayerArg, default_stroke, font_arg, layer, move_text};
use super::{Len, Targets, board_mut, convert, targets};
use crate::{Command, Error, Sel, Session, params};
use coppercraft_model::flip::Flip;
use coppercraft_model::part_text::{set_by_hand, silk_text};
use coppercraft_model::{Id, pcb};
use coppercraft_model::geom::{Placement, pt};
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_TEXT_SET]
}

/// The placed part and the footprint primitive that `Sel::Part { board, id, item }` names.
pub(crate) fn part_item(s: &Session, board: usize, id: u64, item: u64) -> crate::Result<(&pcb::Component, &pcb::Item)> {
    let b = s.project.boards.get(board).ok_or_else(|| Error::Refused(format!("no board {board}")))?;
    let c = b.components.iter().find(|c| c.id == Id(id)).ok_or_else(|| Error::Refused(format!("no component {id} on board {board} (inspect.list lists them)")))?;
    let i = c.footprint.items.iter().find(|i| i.id == Id(item)).ok_or_else(|| Error::Refused(format!("{} has no item {item} in its footprint", c.designator)))?;
    Ok((c, i))
}

/// The same primitive as it lies on the board.
pub(crate) fn part_kind(s: &Session, board: usize, id: u64, item: u64) -> crate::Result<pcb::Kind> {
    let (c, i) = part_item(s, board, id, item)?;
    Ok(convert::placed(&i.kind, &c.placement.xf(), s.project.boards[board].flip(), &c.designator))
}

/// Why something inside a part cannot be changed on its own.
pub(crate) fn owned(c: &pcb::Component, k: &pcb::Kind) -> Error {
    let d = &c.designator;
    let what = match k {
        pcb::Kind::Pad(p) => format!("pad {} of {d}", p.name),
        pcb::Kind::Text(t) => format!("the text {} of {d}", t.text.replace(".Designator", d)),
        _ => format!("this part of {d}"),
    };
    Error::Refused(format!("{what} belongs to its footprint: select {d} itself, or change the footprint in its library and update the PCB"))
}

/// Change one text of a placed part with `f`, which gets where the part lies and says whether it
/// placed the text: a silkscreen designator or comment placed by hand stays there until it is reset.
pub(crate) fn edit(s: &mut Session, board: usize, id: u64, item: u64, f: impl FnOnce(&mut pcb::Text, &Placement) -> crate::Result<bool>) -> crate::Result<()> {
    let (c, i) = part_item(s, board, id, item)?;
    let pcb::Kind::Text(t) = &i.kind else { return Err(owned(c, &i.kind)) };
    let mut t = t.clone();
    let placed = f(&mut t, &c.placement.xf())?;
    let which = silk_text(c, &t);
    let c = board_mut(s, board)?.components.iter_mut().find(|c| c.id == Id(id)).expect("found above");
    if let Some(i) = c.footprint.items.iter_mut().find(|i| i.id == Id(item)) {
        i.kind = pcb::Kind::Text(t);
    }
    if let Some(comment) = which.filter(|_| placed) {
        set_by_hand(c, comment, true);
    }
    Ok(())
}

/// Hand the designator (or comment) of part `id` back to automatic placement: the designator goes
/// to the nearest clear spot beside its part, or above it when there is none, the comment below.
pub(super) fn reset(b: &mut pcb::Board, id: Id, comment: bool) -> crate::Result<()> {
    let c = b.components.iter_mut().find(|c| c.id == id).ok_or_else(|| Error::Refused(format!("no component {} on the board", id.0)))?;
    let d = c.designator.clone();
    set_by_hand(c, comment, false);
    if !super::align::place_text(c, comment, (0, if comment { -1 } else { 1 }), 150_000) {
        return Err(Error::Refused(format!("{d} has no {} text on its silkscreen to place", if comment { "comment" } else { "designator" })));
    }
    if !comment {
        super::designators::tidy(b, Some(&[d]));
    }
    Ok(())
}

/// What `pcb.text.set` changes.
struct Change {
    height: Option<Len>,
    width: Option<Len>,
    stroke: Option<Len>,
    layer: Option<pcb::Layer>,
    rotation: Option<f64>,
    x: Option<Len>,
    y: Option<Len>,
    font: Option<String>,
    bold: Option<bool>,
    italic: Option<bool>,
}

impl Change {
    fn places(&self) -> bool {
        self.x.is_some() || self.y.is_some() || self.rotation.is_some()
    }

    /// Apply it to `t`, which lies on the board through `pl` (the identity for a free string).
    /// `flip` is the board from its other side.
    fn apply(&self, t: &mut pcb::Text, pl: &Placement, flip: Flip) -> crate::Result<()> {
        if let Some(h) = self.height {
            (t.height, t.stroke) = (h.0, default_stroke(h.0));
        }
        t.width = self.width.map(|w| w.0).or(t.width).filter(|w| *w != t.height);
        if let Some(w) = self.stroke { t.stroke = w.0 }
        if let Some(r) = self.rotation {
            t.angle = (if pl.mirror { pl.rotation - r } else { r - pl.rotation }).rem_euclid(360.0);
        }
        if self.font.is_some() || self.bold.is_some() || self.italic.is_some() {
            t.font = font_arg(&t.font, self.font.as_deref(), self.bold, self.italic)?;
            t.on_baseline &= !t.font.is_stroke();
        }
        if let Some(l) = self.layer {
            let l = if pl.mirror { l.other_side(flip) } else { l };
            let last = pcb::Layer::Copper(0).other_side(flip);
            move_text(t, l, last, last, true);
        }
        if self.x.is_some() || self.y.is_some() {
            let at = pl.apply(t.at);
            t.at = pl.unapply(pt(self.x.map_or(at.x, |x| x.0), self.y.map_or(at.y, |y| y.0)));
        }
        Ok(())
    }
}

cmd!(PCB_TEXT_SET, "pcb.text.set", "Edit Strings", "Change the properties of `items`, or the selection, together: free board strings and the designators and comments of parts (`{\"in\": \"part\", ...}`). Give any of `height` (the stroke follows it), `width` (how wide each letter is; default the height), `stroke`, `layer`, `rotation` in degrees as seen on the board, `x`, `y`, and `font` (`stroke` or a TrueType family) with `bold` and `italic`; what is left out stays as it is. Placing or turning a part's text turns its `autoposition` off, so automatic placement leaves it alone; `autoposition: true` puts it back beside its part. Only the silkscreen copy of a designator or comment has it, not one on a fab layer.", edits: true,
    example: json!({"items": [{"in": "part", "board": 0, "id": 12, "item": 3}, {"in": "board", "board": 0, "id": 40}], "height": "1mm", "stroke": "0.15mm", "layer": "top_silk", "rotation": 90}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { items: Option<Vec<Sel>>, height: Option<Len>, width: Option<Len>, stroke: Option<Len>, layer: Option<LayerArg>, rotation: Option<f64>, x: Option<Len>, y: Option<Len>, font: Option<String>, bold: Option<bool>, italic: Option<bool>, autoposition: Option<bool> }
        let a: A = params("pcb.text.set", v)?;
        if let Some((name, _)) = [("height", a.height), ("width", a.width), ("stroke", a.stroke)].iter().find(|x| x.1.is_some_and(|l| l.0 <= 0)) {
            return Err(Error::Refused(format!("the text {name} must be more than 0 (1mm high with a 0.15mm stroke prints well)")));
        }
        let mut c = Change { height: a.height, width: a.width, stroke: a.stroke, layer: None, rotation: a.rotation, x: a.x, y: a.y, font: a.font, bold: a.bold, italic: a.italic };
        if a.autoposition == Some(true) && c.places() {
            return Err(Error::Refused("Autoposition chooses the place and rotation: leave out `autoposition`, or `x`, `y` and `rotation`".into()));
        }
        let items = targets(s, Targets { items: a.items })?;
        for sel in &items {
            let board = sel.board().ok_or_else(|| Error::Refused("pcb.text.set changes text on a board: use sch.label.set for a schematic part's text".into()))?;
            let b = board_mut(s, board)?;
            c.layer = a.layer.as_ref().map(|l| layer(b, l)).transpose()?;
            let flip = b.flip();
            if let Sel::Part { id, item, .. } = *sel {
                edit(s, board, id, item, |t, pl| c.apply(t, pl, flip).map(|()| c.places() || a.autoposition == Some(false)))?;
                let (part, i) = part_item(s, board, id, item)?;
                if let (Some(on), pcb::Kind::Text(t)) = (a.autoposition, &i.kind) {
                    let comment = silk_text(part, t)
                        .ok_or_else(|| Error::Refused(format!("this text of {} has no Autoposition: only its designator and comment on the silkscreen do, so select those", part.designator)))?;
                    if on {
                        reset(board_mut(s, board)?, Id(id), comment)?;
                    }
                }
                continue;
            }
            let i = b.items.iter_mut().find(|i| matches!(*sel, Sel::Board { id, .. } if i.id == Id(id)))
                .ok_or_else(|| Error::Refused("a whole part, or nothing on the board, is in the list: select its designator or comment instead".into()))?;
            if a.autoposition.is_some() {
                return Err(Error::Refused(format!("item {} belongs to no part, so it has no Autoposition: select only designators and comments", i.id.0)));
            }
            let pcb::Kind::Text(t) = &mut i.kind else { return Err(Error::Refused(format!("item {} is not text", i.id.0))) };
            c.apply(t, &Placement::default(), flip)?;
        }
        Ok(json!({"changed": items.len()}))
    });
