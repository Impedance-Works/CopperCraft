//! Paste Special: paste the clipboard from `edit.copy` with options (keep nets, keep designators,
//! paste onto one layer), and the circular form of Paste Array.

use super::board::{LayerArg, layer, move_text};
use super::edit2::{Clip, insert, onto_stack, pasted, rename, shift};
use super::{P, transform};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::geom::Point;
use coppercraft_model::{Id, pcb, sch};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PASTE_SPECIAL]
}

fn clip_of(v: Value) -> Result<Clip> {
    // `edit.copy`'s whole reply is accepted as well as its `clipboard` field.
    let raw = v.get("clipboard").cloned().unwrap_or(v);
    params("edit.paste_special", raw)
}

/// The layer an object on one layer sits on, to move it with "paste on layer".
fn on_layer(k: &mut pcb::Kind) -> Option<&mut pcb::Layer> {
    match k {
        pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } | pcb::Kind::Fill { layer, .. } | pcb::Kind::Region { layer, .. } => Some(layer),
        // Text is moved by `move_text`, which also keeps it readable.
        pcb::Kind::Text(_) => None,
        pcb::Kind::Pour(p) => Some(&mut p.layer),
        pcb::Kind::Dimension(d) => Some(&mut d.layer),
        pcb::Kind::Via(_) | pcb::Kind::Pad(_) => None,
    }
}

cmd!(PASTE_SPECIAL, "edit.paste_special", "Paste Special", "Paste a clipboard from edit.copy so its reference point (`at` of the clipboard, the middle unless the copy chose one) lands on `at`, with options. `keep_nets` (default true) false pastes board copper on no net. `keep_designators` (default false) true keeps R7 instead of giving R? (you then have duplicates to fix). `layer` moves every pasted board object that sits on one layer (tracks, arcs, fills, regions, text, pours) onto that layer, e.g. a top track pasted onto bottom. Otherwise the same as edit.paste, `inline` included.", edits: true,
    example: json!({"clipboard": {"kind": "board", "at": [0, 0], "board_items": []}, "at": ["10mm", "10mm"], "board": 0, "keep_nets": false, "layer": "bottom"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { clipboard: Value, at: P, sheet: Option<usize>, board: Option<usize>, #[serde(default = "yes")] keep_nets: bool, #[serde(default)] keep_designators: bool, layer: Option<LayerArg>, #[serde(default)] inline: bool }
        fn yes() -> bool { true }
        let a: A = params("edit.paste_special", v)?;
        let mut clip = clip_of(a.clipboard)?;
        let board = clip.kind == "board";
        let target = if board { a.board } else { a.sheet }.unwrap_or(0);
        if a.layer.is_some() && !board {
            return Err(Error::Refused("`layer` is for board objects; leave it out when pasting on a sheet".into()));
        }
        let from = clip.last_copper;
        if board {
            let b = s.project.boards.get(target).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {target}")))?;
            onto_stack(&mut clip, b, a.layer.is_some())?;
        }
        if !a.keep_nets {
            for i in clip.board_items.iter_mut().chain(clip.components.iter_mut().flat_map(|c| &mut c.footprint.items)) {
                i.each_net(|net| *net = None);
                if let pcb::Kind::Pour(p) = &mut i.kind {
                    p.fill.clear();
                }
            }
        }
        if let Some(l) = &a.layer {
            let b = s.project.boards.get(target).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {target}")))?;
            let l = layer(b, l)?;
            let last = pcb::Layer::Copper(b.stack.copper_count().max(2) as u8 - 1);
            let was_last = from.map_or(last, pcb::Layer::Copper);
            for i in &mut clip.board_items {
                let pour = matches!(i.kind, pcb::Kind::Pour(_));
                if (i.net.is_some() || pour) && !l.is_copper() {
                    let what = if pour { "a pour" } else { "copper on a net" };
                    let fix = if pour { "paste onto a copper layer" } else { "paste onto a copper layer, or set keep_nets false" };
                    return Err(Error::Refused(format!("the clipboard has {what} and {} is not copper: {fix}", l.word())));
                }
                if let pcb::Kind::Text(t) = &mut i.kind {
                    move_text(t, l, was_last, last, true);
                } else if let Some(at) = on_layer(&mut i.kind) {
                    *at = l;
                }
            }
        }
        let names = designators(&clip);
        let delta = shift(a.at.pt(), clip.at)?;
        let before = s.project.clone();
        let (new, warning) = insert(s, clip, delta, target)?;
        if a.keep_designators {
            restore_designators(s, &new, &names);
        }
        s.selection = new.clone();
        let mut out = pasted(json!({"pasted": new.len(), "items": new}), warning);
        super::inline::landed(s, &before, &new, a.inline, &mut out)?;
        Ok(out)
    });

/// The designators of the copied parts, in the order they are pasted.
pub(super) fn designators(clip: &Clip) -> Vec<String> {
    if clip.kind == "board" {
        clip.components.iter().map(|c| c.designator.clone()).collect()
    } else {
        clip.sheet_items.iter().filter_map(|i| match &i.kind { sch::Kind::Component(c) => Some(c.designator.clone()), _ => None }).collect()
    }
}

/// Put the copied designators back on the pasted parts, in the order they were pasted.
pub(super) fn restore_designators(s: &mut Session, new: &[Sel], names: &[String]) {
    let mut names = names.iter();
    for sel in new {
        match *sel {
            Sel::Board { board, id } => {
                if let Some(c) = s.project.boards.get_mut(board).and_then(|b| b.components.iter_mut().find(|c| c.id == Id(id))) {
                    rename(c, names.next().cloned().unwrap_or_default());
                }
            }
            Sel::Sheet { sheet, id } => {
                if let Some(sch::Kind::Component(c)) = s.project.sheets.get_mut(sheet).and_then(|sh| sh.items.iter_mut().find(|i| i.id == Id(id))).map(|i| &mut i.kind) {
                    c.designator = names.next().cloned().unwrap_or_default();
                }
            }
            Sel::Part { .. } => {}
        }
    }
}

/// Turn the copies of a circular Paste Array: copy `k` goes round `center` by `k * step` degrees,
/// turning with it when `rotate` is set (otherwise it only moves).
pub(super) fn turn_copy(s: &mut Session, sels: &[Sel], center: Point, first: Point, deg: f64, rotate: bool) -> Result<()> {
    if deg == 0.0 {
        return Ok(());
    }
    let shift = center + (first - center).rotated(deg) - first;
    for &sel in sels {
        if rotate {
            transform(s, sel, &|p| center + (p - center).rotated(deg), deg)?;
        } else {
            transform(s, sel, &|p| p + shift, 0.0)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::{Project, pcb};
    use serde_json::json;

    fn board() -> Session {
        let mut s = crate::session_with(Project::new("t"));
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "40mm"]})).unwrap();
        s
    }

    #[test]
    fn paste_special_moves_layer_and_drops_nets() {
        let mut s = board();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "net": "GND", "points": [["2mm", "2mm"], ["6mm", "2mm"]], "width": "0.25mm"})).unwrap();
        s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R7"})).unwrap();
        let all: Vec<_> = s.project.boards[0].items.iter().map(|i| json!({"in": "board", "board": 0, "id": i.id.0})).chain(s.project.boards[0].components.iter().map(|c| json!({"in": "board", "board": 0, "id": c.id.0}))).collect();
        let clip = s.run("edit.copy", json!({"items": all})).unwrap();
        let r = s.run("edit.paste_special", json!({"clipboard": clip, "at": ["20mm", "20mm"], "layer": "bottom", "keep_nets": false, "keep_designators": true})).unwrap();
        assert_eq!(r["pasted"], 2);
        let b = &s.project.boards[0];
        let new = b.items.last().unwrap();
        assert!(matches!(new.kind, pcb::Kind::Track { layer: pcb::Layer::Copper(1), .. }) && new.net.is_none());
        assert_eq!(b.components.iter().filter(|c| c.designator == "R7").count(), 2);
        // The silkscreen designator follows the part's name.
        let silk = |c: &pcb::Component| c.footprint.items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Text(t) if t.text == c.designator)).count();
        assert!(b.components.iter().all(|c| silk(c) > 0));
        s.run("edit.paste", json!({"clipboard": clip, "at": [0, 0]})).unwrap();
        let c = s.project.boards[0].components.last().unwrap();
        assert!(c.designator == "R?" && silk(c) > 0);
        // A track on a net cannot go to a silk layer while it keeps its net.
        assert!(s.run("edit.paste_special", json!({"clipboard": clip, "at": [0, 0], "layer": "top_overlay"})).is_err());
    }

    #[test]
    fn bottom_text_still_reads_on_a_board_with_more_or_fewer_layers() {
        let mut s = board();
        s.run("pcb.board.add", json!({"name": "Four"})).unwrap();
        s.run("pcb.stackup", json!({"board": 1, "layers": 4})).unwrap();
        for (from, to, last) in [(0, 1, 3), (1, 0, 1)] {
            let id = s.run("pcb.place.text", json!({"board": from, "at": ["10mm", "10mm"], "text": "REV A", "layer": "bottom"})).unwrap()["id"].clone();
            let clip = s.run("edit.copy", json!({"items": [{"in": "board", "board": from, "id": id}]})).unwrap();
            s.run("edit.paste_special", json!({"clipboard": clip, "at": ["20mm", "20mm"], "board": to, "layer": "bottom"})).unwrap();
            let pcb::Kind::Text(t) = &s.project.boards[to].items.last().unwrap().kind else { panic!() };
            assert_eq!((t.layer, t.mirror), (pcb::Layer::Copper(last), true), "board {from} to {to}");
        }
    }

    #[test]
    fn plain_paste_keeps_bottom_copper_on_the_bottom() {
        let mut s = board();
        s.run("pcb.board.add", json!({"name": "Four"})).unwrap();
        s.run("pcb.stackup", json!({"board": 1, "layers": 4})).unwrap();
        for (from, to, last) in [(0, 1, 3), (1, 0, 1)] {
            let start = s.project.boards[from].items.len();
            s.run("pcb.place.line", json!({"board": from, "layer": if from == 0 { 1 } else { 3 }, "points": [["2mm", "2mm"], ["6mm", "2mm"]], "width": "0.25mm"})).unwrap();
            s.run("pcb.place.via", json!({"board": from, "at": ["6mm", "2mm"], "net": "GND", "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
            s.run("pcb.place.text", json!({"board": from, "at": ["10mm", "10mm"], "text": "REV A", "layer": "bottom"})).unwrap();
            s.run("pcb.place.fill", json!({"board": from, "layer": "bottom", "a": ["2mm", "6mm"], "b": ["4mm", "7mm"]})).unwrap();
            s.run("pcb.place.region", json!({"board": from, "layer": "bottom", "points": [["6mm", "6mm"], ["8mm", "6mm"], ["8mm", "7mm"]]})).unwrap();
            s.run("pcb.place.pad", json!({"board": from, "layer": "bottom", "at": ["2mm", "9mm"], "size": ["1mm", "1mm"], "name": "TP1"})).unwrap();
            s.run("pcb.pour.add", json!({"board": from, "net": "GND", "layer": "bottom", "points": [["12mm", "2mm"], ["16mm", "2mm"], ["16mm", "6mm"]]})).unwrap();
            let items: Vec<_> = s.project.boards[from].items[start..].iter().map(|i| json!({"in": "board", "board": from, "id": i.id.0})).collect();
            let clip = s.run("edit.copy", json!({"items": items})).unwrap();
            for cmd in ["edit.paste", "edit.paste_special"] {
                s.run(cmd, json!({"clipboard": clip, "at": ["20mm", "20mm"], "board": to})).unwrap();
                let new = &s.project.boards[to].items;
                for i in &new[new.len() - 7..] {
                    match &i.kind {
                        pcb::Kind::Track { layer, .. } => assert_eq!(*layer, pcb::Layer::Copper(last), "{cmd} {from} to {to}"),
                        pcb::Kind::Via(v) => assert_eq!((v.from, v.to), (pcb::Layer::Copper(0), pcb::Layer::Copper(last)), "{cmd} {from} to {to}"),
                        pcb::Kind::Text(t) => assert_eq!((t.layer, t.mirror), (pcb::Layer::Copper(last), true), "{cmd} {from} to {to}"),
                        pcb::Kind::Fill { layer, .. } | pcb::Kind::Region { layer, .. } => assert_eq!(*layer, pcb::Layer::Copper(last), "{cmd} {from} to {to}"),
                        pcb::Kind::Pad(p) => assert_eq!(p.layer, pcb::Layer::Copper(last), "{cmd} {from} to {to}"),
                        pcb::Kind::Pour(p) => assert_eq!(p.layer, pcb::Layer::Copper(last), "{cmd} {from} to {to}"),
                        k => panic!("{k:?}"),
                    }
                }
            }
        }
        // An inner layer the target lacks is refused by name, and nothing is pasted.
        let id = s.run("pcb.place.line", json!({"board": 1, "layer": 2, "points": [["2mm", "4mm"], ["6mm", "4mm"]], "width": "0.25mm"})).unwrap()["ids"][0].clone();
        let clip = s.run("edit.copy", json!({"items": [{"in": "board", "board": 1, "id": id}]})).unwrap();
        let n = s.project.boards[0].items.len();
        let e = s.run("edit.paste", json!({"clipboard": clip, "at": [0, 0], "board": 0})).unwrap_err().to_string();
        assert!(e.contains("inner layer 2"), "{e}");
        assert_eq!(s.project.boards[0].items.len(), n);
        // Choosing a layer moves it there instead.
        s.run("edit.paste_special", json!({"clipboard": clip, "at": ["20mm", "20mm"], "board": 0, "layer": "bottom"})).unwrap();
        assert!(matches!(s.project.boards[0].items.last().unwrap().kind, pcb::Kind::Track { layer: pcb::Layer::Copper(1), .. }));
    }

    #[test]
    fn a_paste_array_keeps_designators_only_when_asked() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let id = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": "R7"})).unwrap()["id"].clone();
        let clip = s.run("edit.copy", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]})).unwrap()["clipboard"].clone();
        for (extra, want) in [(json!(null), "R?"), (json!(false), "R?"), (json!(true), "R7")] {
            let mut p = json!({"clipboard": clip, "at": ["2000mil", 0], "count": 3, "step": [0, "-400mil"], "sheet": 0});
            if !extra.is_null() {
                p["keep_designators"] = extra;
            }
            s.run("edit.paste_array", p).unwrap();
            let names: Vec<_> = s.project.sch_components().map(|(_, c)| c.designator.clone()).collect();
            assert_eq!(names, ["R7", want, want, want]);
            s.run("edit.undo", json!({})).unwrap();
        }
    }

    #[test]
    fn circular_paste_array_goes_round_the_centre() {
        let mut s = board();
        let v = s.run("pcb.place.via", json!({"board": 0, "at": ["30mm", "20mm"], "net": "GND", "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        let clip = s.run("edit.copy", json!({"items": [{"in": "board", "board": 0, "id": v["id"]}]})).unwrap();
        let r = s.run("edit.paste_array", json!({"clipboard": clip, "at": ["30mm", "20mm"], "count": 4, "center": ["20mm", "20mm"], "board": 0})).unwrap();
        assert_eq!(r["copies"], 4);
        let mut at: Vec<(i64, i64)> = s.project.boards[0].items.iter().filter_map(|i| match &i.kind { pcb::Kind::Via(v) => Some((v.at.x / 1_000_000, v.at.y / 1_000_000)), _ => None }).collect();
        at.sort();
        assert_eq!(at, vec![(10, 20), (20, 10), (20, 30), (30, 20), (30, 20)]);
        // A part turns with the array unless `rotate` is false.
        let f = s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["30mm", "30mm"]})).unwrap();
        let clip = s.run("edit.copy", json!({"items": [{"in": "board", "board": 0, "id": f["id"]}]})).unwrap();
        s.run("edit.paste_array", json!({"clipboard": clip, "at": ["30mm", "30mm"], "count": 2, "center": ["20mm", "30mm"], "angle": 90, "board": 0})).unwrap();
        let c = s.project.boards[0].components.last().unwrap();
        assert_eq!((c.placement.at.x, c.placement.at.y, c.placement.rotation), (20_000_000, 40_000_000, 90.0));
    }
}
