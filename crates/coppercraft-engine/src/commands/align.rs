//! Edit > Align: Align To Grid, Move All Components Origin To Grid and Position Component Text.
//! Align and Distribute themselves are `edit.align` (edit2.rs).

use super::{Len, Targets, anchor, board_mut, targets, transform};
use crate::sch_snap::land;
use crate::{Command, Error, Sel, Session, params};
use coppercraft_model::geom::{Coord, Point, Rect};
use coppercraft_model::part_text;
use coppercraft_model::pcb::{self, Layer};
use coppercraft_parts::label::{part_box, put_text, world_rect};
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&EDIT_ALIGN_TO_GRID, &EDIT_ORIGINS_TO_GRID, &EDIT_POSITION_TEXT]
}

pub(super) fn grid(g: Option<Len>, default: Coord) -> crate::Result<Coord> {
    let g = g.map_or(default, |g| g.0);
    if g <= 0 {
        return Err(Error::Refused("grid must be more than 0 (for example \"0.25mm\" or \"5mil\")".into()));
    }
    Ok(g)
}

/// Move each object by the step that puts its anchor (a part's origin, a via's centre, a track's
/// first end) on the grid. Locked parts are left where they are. Returns how many moved, were on
/// the grid already, had no anchor and were locked.
fn to_grid(s: &mut Session, items: &[Sel], g: Coord) -> crate::Result<(usize, usize, usize, Vec<String>)> {
    let (mut moved, mut on_grid, mut no_anchor, mut locked) = (0, 0, 0, vec![]);
    for &sel in items {
        if let Sel::Board { board, id } = sel
            && let Some(c) = s.project.boards.get(board).and_then(|b| b.components.iter().find(|c| c.id.0 == id))
            && c.locked
        {
            locked.push(c.designator.clone());
            continue;
        }
        if let Some(name) = super::drag::locked_part(s, sel) {
            locked.push(name);
            continue;
        }
        let Some(at) = anchor(s, sel) else {
            no_anchor += 1;
            continue;
        };
        let d = land(at, Point::ZERO, g);
        if d != Point::ZERO {
            transform(s, sel, &|p| p + d, 0.0)?;
            moved += 1;
        } else {
            on_grid += 1;
        }
    }
    Ok((moved, on_grid, no_anchor, locked))
}

cmd!(EDIT_ALIGN_TO_GRID, "edit.align.align_to_grid", "Align To Grid", "Move `items` (or the selection) onto the `grid` (default 0.25 mm): each part's origin, via, pad or text anchor, or a track's first end, goes to the nearest grid point and the rest of the object follows. Locked parts stay put.", edits: true,
    example: json!({"grid": "0.5mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(flatten)] t: Targets, grid: Option<Len> }
        let a: A = params("edit.align.align_to_grid", v)?;
        let g = grid(a.grid, coppercraft_model::geom::mm(0.25))?;
        let items = targets(s, a.t)?;
        let (moved, on_grid, no_anchor, locked) = to_grid(s, &items, g)?;
        Ok(json!({"moved": moved, "on_grid": on_grid, "no_anchor": no_anchor, "locked": locked, "grid": g}))
    });

cmd!(EDIT_ORIGINS_TO_GRID, "edit.align.move_all_components_origin_to_grid", "Move All Components Origin To Grid", "Put the origin of every part on the board onto the `grid` (default 0.25 mm), so later moves stay on grid. Locked parts stay put.", edits: true,
    example: json!({"board": 0, "grid": "0.5mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, grid: Option<Len> }
        let a: A = params("edit.align.move_all_components_origin_to_grid", v)?;
        let g = grid(a.grid, coppercraft_model::geom::mm(0.25))?;
        let items: Vec<Sel> = board_mut(s, a.board)?.components.iter().map(|c| Sel::Board { board: a.board, id: c.id.0 }).collect();
        let (moved, on_grid, no_anchor, locked) = to_grid(s, &items, g)?;
        Ok(json!({"moved": moved, "on_grid": on_grid, "no_anchor": no_anchor, "locked": locked, "grid": g}))
    });

/// Where a text goes around its part, as a column (-1 left, 0 centre, 1 right) and a row (-1 below, 0 middle, 1 above).
fn position(name: &str) -> Option<(i8, i8)> {
    Some(match name.to_ascii_lowercase().replace(['-', '_', ' '], "").as_str() {
        "topleft" => (-1, 1),
        "top" | "topcenter" | "topcentre" => (0, 1),
        "topright" => (1, 1),
        "left" | "centerleft" | "centreleft" => (-1, 0),
        "center" | "centre" => (0, 0),
        "right" | "centerright" | "centreright" => (1, 0),
        "bottomleft" => (-1, -1),
        "bottom" | "bottomcenter" | "bottomcentre" => (0, -1),
        "bottomright" => (1, -1),
        _ => return None,
    })
}

/// A pad's box in the footprint frame, over every layer of its stack: the top, inner and bottom sizes.
fn pad_box(p: &pcb::Pad) -> Rect {
    let mut q = p.clone();
    let mut r = coppercraft_parts::tidy::pad_rect(&q);
    for (_, size) in [&p.bottom, &p.mid].into_iter().flatten() {
        q.size = *size;
        r = r.union(coppercraft_parts::tidy::pad_rect(&q));
    }
    r
}

/// A part's box for Align and Distribute, as Altium uses: every primitive of its footprint
/// (pads, silk, courtyard, body outlines) but not its designator or comment text, on the board.
pub(crate) fn body_box(c: &pcb::Component) -> Rect {
    let pl = &c.placement.xf();
    let mut r = Rect::EMPTY;
    for i in &c.footprint.items {
        r = r.union(match &i.kind {
            pcb::Kind::Track { a, b, width, .. } => Rect::new(pl.apply(*a), pl.apply(*b)).inflate(width / 2),
            pcb::Kind::Arc { arc, width, .. } => world_rect(pl, arc.bbox()).inflate(width / 2),
            pcb::Kind::Pad(p) => world_rect(pl, pad_box(p)),
            pcb::Kind::Via(v) => Rect::new(pl.apply(v.at), pl.apply(v.at)).inflate(v.diameter / 2),
            pcb::Kind::Fill { a, b, angle, .. } => coppercraft_model::outline::fill_ring(*a, *b, *angle).into_iter().map(|p| pl.apply(p)).collect(),
            pcb::Kind::Region { polygon, .. } => world_rect(pl, polygon.bbox()),
            pcb::Kind::Pour(p) => world_rect(pl, p.outline.iter().copied().collect()),
            pcb::Kind::Text(_) => Rect::EMPTY,
            pcb::Kind::Dimension(d) => world_rect(pl, d.bbox()),
        });
    }
    if r.is_empty() { Rect::new(pl.at, pl.at) } else { r }
}

/// The box free board text covers, from the strokes the Gerber plots.
pub(super) fn board_text_box(t: &pcb::Text) -> Rect {
    let r: Rect = coppercraft_gerber::font::board_text(t).into_iter().flat_map(|(a, b)| [a, b]).collect();
    if r.is_empty() { Rect::new(t.at, t.at) } else { r.inflate(t.stroke / 2) }
}

/// Put one of a part's texts at `cell` around its box, reading left to right on the board.
/// Returns false when the part has no such text.
pub(super) fn place_text(c: &mut pcb::Component, comment: bool, cell: (i8, i8), gap: Coord) -> bool {
    let value = coppercraft_model::param(&c.params, "Value").or_else(|| coppercraft_model::param(&c.params, "Comment")).unwrap_or("").to_string();
    let shown = if comment { value.clone() } else { c.designator.clone() };
    let (pl, bx, designator) = (c.placement.xf(), part_box(&c.footprint, &c.placement.xf()), c.designator.clone());
    let Some(item) = c.footprint.items.iter_mut().find(|i| match &i.kind {
        pcb::Kind::Text(t) if matches!(t.layer, Layer::TopOverlay | Layer::BottomOverlay) => {
            if comment { (!value.is_empty() && t.text == value) || t.text == ".Comment" } else { t.text == designator || t.text == ".Designator" }
        }
        _ => false,
    }) else {
        return false;
    };
    let pcb::Kind::Text(t) = &mut item.kind else { return false };
    put_text(t, &shown, &pl, bx, cell, gap);
    true
}

cmd!(EDIT_POSITION_TEXT, "edit.align.position_component_text", "Position Component Text", "Move the designator and/or comment of `designators` (or the selected parts, or every part) to a spot around each part's courtyard: `designator` and `comment` each take top-left, top, top-right, left, center, right, bottom-left, bottom or bottom-right (leave one out to keep it where it is). The text turns to read left to right, `gap` (default 0.15 mm) clear of the courtyard. Text placed by hand stays put unless its part is named or selected.", edits: true,
    example: json!({"board": 0, "designator": "top", "comment": "bottom"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, designators: Option<Vec<String>>, designator: Option<String>, comment: Option<String>, gap: Option<Len> }
        let a: A = params("edit.align.position_component_text", v)?;
        let cell = |p: &Option<String>| -> crate::Result<Option<(i8, i8)>> {
            p.as_deref().map(|n| position(n).ok_or_else(|| Error::Refused(format!("position `{n}` is not one (use top-left, top, top-right, left, center, right, bottom-left, bottom or bottom-right)")))).transpose()
        };
        let (dc, cc) = (cell(&a.designator)?, cell(&a.comment)?);
        if dc.is_none() && cc.is_none() {
            return Err(Error::Refused("say where the text goes: `designator` and/or `comment`, for example \"top\"".into()));
        }
        if a.gap.is_some_and(|g| g.0 < 0) {
            return Err(Error::Refused("gap cannot be negative: give a length such as \"0.15mm\", or leave it out".into()));
        }
        if a.designators.as_ref().is_some_and(|d| d.is_empty()) {
            return Err(Error::Refused("no parts named: give `designators`, or leave it out for every part".into()));
        }
        let gap = a.gap.map_or(150_000, |g| g.0);
        let selected: Vec<u64> = s.selection.iter().filter_map(|x| if let Sel::Board { board, id } = x { (*board == a.board).then_some(*id) } else { None }).collect();
        let b = board_mut(s, a.board)?;
        let pick: Vec<usize> = match &a.designators {
            Some(names) => names
                .iter()
                .map(|n| b.components.iter().position(|c| c.designator.eq_ignore_ascii_case(n)).ok_or_else(|| Error::Refused(format!("no component {n} on the board (update the PCB first)"))))
                .collect::<crate::Result<_>>()?,
            None => {
                let sel: Vec<usize> = (0..b.components.len()).filter(|&i| selected.contains(&b.components[i].id.0)).collect();
                if sel.is_empty() { (0..b.components.len()).collect() } else { sel }
            }
        };
        let all = a.designators.is_none() && !b.components.iter().any(|c| selected.contains(&c.id.0));
        let (mut moved, mut missing) = (vec![], vec![]);
        for i in pick {
            let c = &mut b.components[i];
            let mut any = false;
            for (want, comment) in [(dc, false), (cc, true)] {
                if let Some(cell) = want {
                    if all && part_text::by_hand(c, comment) {
                        missing.push(format!("{0}'s {1} was placed by hand (name {0} in `designators` to move it)", c.designator, if comment { "comment" } else { "designator" }));
                    } else if place_text(c, comment, cell, gap) {
                        part_text::set_by_hand(c, comment, false);
                        any = true;
                    } else {
                        missing.push(format!("{} has no {} on the silkscreen", c.designator, if comment { "comment" } else { "designator" }));
                    }
                }
            }
            if any {
                moved.push(c.designator.clone());
            }
        }
        Ok(json!({"moved": moved, "skipped": missing}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::geom::mm;
    use serde_json::json;

    fn board() -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["600mil", "2100mil"], "designator": "R1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["600mil", "1800mil"], "designator": "R2"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["10.1mm", "5.07mm"]})).unwrap();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R2", "at": ["20mm", "5mm"], "rotation": 90})).unwrap();
        s
    }

    #[test]
    fn schematic_parts_snap_to_the_sheet_grid() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let r = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["630mil", "2080mil"], "designator": "R1"})).unwrap();
        let sel = json!({"in": "sheet", "sheet": 0, "id": r["id"]});
        s.run("edit.select", json!({"items": [sel]})).unwrap();
        let r = s.run("edit.align.align_to_grid", json!({"grid": "100mil"})).unwrap();
        assert_eq!(r["moved"], 1, "{r:#}");
        let at = s.project.sheets[0].items.iter().find_map(|i| if let coppercraft_model::sch::Kind::Component(c) = &i.kind { Some(c.placement.at) } else { None }).unwrap();
        assert_eq!((at.x, at.y), (600 * 25_400, 2100 * 25_400));
    }

    #[test]
    fn origins_snap_to_the_grid() {
        let mut s = board();
        let r = s.run("edit.align.move_all_components_origin_to_grid", json!({"board": 0, "grid": "0.5mm"})).unwrap();
        assert_eq!(r["moved"], 1, "{r:#}");
        assert_eq!((r["on_grid"].as_u64(), r["no_anchor"].as_u64()), (Some(1), Some(0)), "{r:#}");
        assert_eq!(r["grid"].as_i64(), Some(mm(0.5)), "{r:#}");
        let c = &s.project.boards[0].components[0];
        assert_eq!((c.placement.at.x, c.placement.at.y), (mm(10.0), mm(5.0)));
        assert!(s.run("edit.align.align_to_grid", json!({"items": [], "grid": 0})).is_err());
    }

    #[test]
    fn align_to_grid_counts_moved_on_grid_and_locked() {
        let mut s = board();
        s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["15.1mm", "5mm"], "designator": "R3"})).unwrap();
        s.run("pcb.component.set", json!({"board": 0, "designator": "R3", "locked": true})).unwrap();
        let items: Vec<_> = s.project.boards[0].components.iter().map(|c| json!({"in": "board", "board": 0, "id": c.id.0})).collect();
        let r = s.run("edit.align.align_to_grid", json!({"items": items, "grid": "0.5mm"})).unwrap();
        assert_eq!((r["moved"].as_u64(), r["on_grid"].as_u64(), r["no_anchor"].as_u64()), (Some(1), Some(1), Some(0)), "{r:#}");
        assert_eq!(r["locked"], json!(["R3"]), "{r:#}");
        assert_eq!(r["grid"].as_i64(), Some(mm(0.5)), "{r:#}");
    }

    #[test]
    fn designator_goes_above_and_reads_left_to_right() {
        let mut s = board();
        let r = s.run("edit.align.position_component_text", json!({"board": 0, "designator": "top"})).unwrap();
        assert_eq!(r["moved"].as_array().unwrap().len(), 2, "{r:#}");
        let b = &s.project.boards[0];
        for c in &b.components {
            let bx = super::part_box(&c.footprint, &c.placement.xf());
            let t = c.footprint.items.iter().find_map(|i| if let coppercraft_model::pcb::Kind::Text(t) = &i.kind { (t.text == c.designator || t.text == ".Designator").then(|| t.clone()) } else { None }).unwrap();
            let tb = coppercraft_parts::label::text_box(&c.placement.xf(), &t, &c.designator);
            // Above the courtyard by the gap, centred over it, and wider than tall (upright).
            assert!((tb.min.y - (bx.max.y + 150_000)).abs() <= 2, "{} at {:?} over {:?}", c.designator, tb, bx);
            assert!(((tb.min.x + tb.max.x) / 2 - (bx.min.x + bx.max.x) / 2).abs() <= 2, "{}", c.designator);
            assert!(tb.max.x - tb.min.x > tb.max.y - tb.min.y, "{} not upright", c.designator);
        }
        let e = s.run("edit.align.position_component_text", json!({"board": 0, "designator": "upstairs"})).unwrap_err().to_string();
        assert!(e.contains("top-left"), "{e}");
        let e = s.run("edit.align.position_component_text", json!({"board": 0, "designators": ["R9"], "designator": "top"})).unwrap_err().to_string();
        assert!(e.contains("R9"), "{e}");
    }

    /// Where a part's designator sits: how far off the middle of its courtyard, and how far above it.
    fn designator_offset(c: &coppercraft_model::pcb::Component) -> (i64, i64) {
        let bx = super::part_box(&c.footprint, &c.placement.xf());
        let t = c.footprint.items.iter().find_map(|i| if let coppercraft_model::pcb::Kind::Text(t) = &i.kind { (t.text == c.designator).then_some(t) } else { None }).unwrap();
        let tb = coppercraft_parts::label::text_box(&c.placement.xf(), t, &c.designator).inflate(t.stroke / 2);
        assert!(tb.width() > tb.height(), "{} not upright", c.designator);
        ((tb.min.x + tb.max.x - bx.min.x - bx.max.x) / 2, tb.min.y - bx.max.y)
    }

    #[test]
    fn a_placed_part_has_its_designator_centred_above_it() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        for (k, (part, name)) in [("RES-0603", "R1234"), ("OPAMP-DUAL-SOIC8", "U1"), ("HDR-1x04-2.54", "J12")].into_iter().enumerate() {
            s.run("sch.place.part", json!({"sheet": 0, "part": part, "at": [format!("{}mil", 1000 + 2000 * k), "2100mil"], "designator": name})).unwrap();
        }
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        for (k, (rotation, bottom)) in [(90, false), (180, false), (0, true), (90, true)].into_iter().enumerate() {
            s.run("pcb.place.footprint", json!({"part": "OPAMP-DUAL-SOIC8", "at": [format!("{}mm", 8 + 11 * k), "20mm"], "rotation": rotation, "bottom": bottom, "designator": format!("U10{k}")})).unwrap();
        }
        let b = &s.project.boards[0];
        assert_eq!(b.components.len(), 7);
        for c in &b.components {
            let (off, gap) = designator_offset(c);
            assert!(off.abs() <= 2 && (gap - 250_000).abs() <= 2, "{}: {off} nm off centre, {gap} nm above", c.designator);
        }
    }

    #[test]
    fn a_library_part_with_its_own_designator_spot_keeps_it() {
        use coppercraft_model::pcb::Kind;
        let mut s = crate::session();
        let mut p = s.library.get("RES-0603").unwrap().clone();
        p.id = "MINE".into();
        let own = coppercraft_model::geom::pt(mm(1.5), mm(-2.0));
        for i in &mut p.footprint.items {
            if let Kind::Text(t) = &mut i.kind {
                t.at = own;
            }
        }
        s.library.parts.push(p);
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.footprint", json!({"part": "MINE", "at": ["5mm", "5mm"], "rotation": 90, "designator": "R1"})).unwrap();
        let c = &s.project.boards[0].components[0];
        let t = c.footprint.items.iter().find_map(|i| if let Kind::Text(t) = &i.kind { Some(t) } else { None }).unwrap();
        assert_eq!((t.at, t.angle, t.text.as_str()), (own, 0.0, "R1"));
    }

    #[test]
    fn parts_align_by_their_footprint_box_not_their_origin() {
        // R1 lies flat and R2 stands on end, so their origins and boxes disagree.
        let mut s = board();
        let ids: Vec<_> = s.project.boards[0].components.iter().map(|c| json!({"in": "board", "board": 0, "id": c.id.0})).collect();
        let edge = |s: &Session, f: fn(coppercraft_model::geom::Rect) -> i64| s.project.boards[0].components.iter().map(|c| f(super::body_box(c))).collect::<Vec<_>>();
        s.run("edit.align", json!({"items": ids, "mode": "left"})).unwrap();
        let l = edge(&s, |r| r.min.x);
        assert_eq!(l[0], l[1]);
        let o = &s.project.boards[0].components;
        assert_ne!(o[0].placement.at.x, o[1].placement.at.x, "origins differ when the boxes line up");
        s.run("edit.align", json!({"items": ids, "mode": "top"})).unwrap();
        let t = edge(&s, |r| r.max.y);
        assert_eq!(t[0], t[1]);
        // The box leaves out the designator: it is the same with the text moved far away.
        let c = s.project.boards[0].components[0].clone();
        let mut far = c.clone();
        for i in &mut far.footprint.items {
            if let coppercraft_model::pcb::Kind::Text(t) = &mut i.kind {
                t.at = coppercraft_model::geom::pt(mm(40.0), mm(40.0));
            }
        }
        assert_eq!(super::body_box(&c), super::body_box(&far));
    }

    #[test]
    fn align_and_picking_use_the_widest_size_of_a_pad_stack() {
        use coppercraft_model::geom::pt;
        use coppercraft_model::pcb::{Kind, PadShape};
        let mut s = board();
        let r1 = s.project.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap();
        for i in &mut r1.footprint.items {
            let Kind::Pad(p) = &mut i.kind else { continue };
            if p.name == "1" {
                p.bottom = Some((PadShape::Rect, pt(mm(4.0), mm(4.0))));
            } else if p.name == "2" {
                p.mid = Some((PadShape::Rect, pt(mm(4.0), mm(4.0))));
            }
        }
        let r1 = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap();
        let pad_one = r1.footprint.items.iter().find_map(|i| if let Kind::Pad(p) = &i.kind { (p.name == "1").then(|| r1.placement.apply(p.at)) } else { None }).unwrap();
        let press = pt(pad_one.x, pad_one.y + mm(1.5));
        assert!(super::body_box(r1).contains(press), "{:?} misses the bottom copper at {press:?}", super::body_box(r1));
        let target = super::body_box(s.project.boards[0].components.iter().find(|c| c.designator == "R2").unwrap()).max.x;
        let ids: Vec<_> = s.project.boards[0].components.iter().map(|c| json!({"in": "board", "board": 0, "id": c.id.0})).collect();
        s.run("edit.align", json!({"items": ids, "mode": "right"})).unwrap();
        let r1 = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap();
        let right = r1.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(r1.placement.apply(p.at).x) } else { None }).max().unwrap();
        assert_eq!(right + mm(2.0), target, "the part is aligned by its 4 mm inner pad");
    }
}
