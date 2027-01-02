//! Clipboard and arrange commands: copy, paste, duplicate, align, mirror, and select connected copper.
//! The clipboard is plain JSON (`edit.copy` returns it, `edit.paste` takes it), so an agent can keep
//! several, edit one, or carry it between projects.

use super::{Len, P, Targets, anchor, board_mut, reflect, sheet_mut, targets, transform};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::geom::{Point, Rect, pt};
use coppercraft_model::{Id, pcb, rooms, sch};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&EDIT_COPY, &EDIT_PASTE, &EDIT_DUPLICATE, &EDIT_ALIGN, &EDIT_SPACING, &EDIT_MIRROR, &PCB_SELECT_CONNECTED, &PCB_LOCK, &PCB_UNLOCK, &PCB_ARRANGE_RECTANGLE, &PCB_ARRANGE_SHEET]
}

/// Copied objects. `at` is the middle of the copy: paste puts that point where you ask.
#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Clip {
    pub kind: String,
    pub at: Point,
    #[serde(default)]
    pub sheet_items: Vec<sch::Item>,
    #[serde(default)]
    pub board_items: Vec<pcb::Item>,
    #[serde(default)]
    pub components: Vec<pcb::Component>,
    /// What the copied keepouts keep out, when not everything.
    #[serde(default)]
    pub keepout_kinds: Vec<pcb::KeepOutKinds>,
    /// The names of the copied copper's nets: every net number in the clipboard indexes this list,
    /// since one board's numbers mean other nets on another board.
    #[serde(default)]
    pub nets: Vec<String>,
    /// The id of the sheet or board it was copied from, so a paste without one goes back there
    /// even after another document is added or removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Id>,
    /// The bottom copper layer's index on the board the objects came from, which says which side
    /// its `Copper` layers were on: another board may have more or fewer of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_copper: Option<u8>,
}

/// Renumber the nets of a copy from board `b` into `names`.
fn name_nets(i: &mut pcb::Item, b: &pcb::Board, names: &mut Vec<String>) {
    i.each_net(|net| {
        *net = net.and_then(|n| b.net_name(n)).map(|name| {
            let at = names.iter().position(|x| x == name).unwrap_or_else(|| {
                names.push(name.to_string());
                names.len() - 1
            });
            pcb::NetId(at as u32)
        });
    });
}

/// Turn the clipboard's net numbers into `b`'s, adding nets it does not have yet. False when a
/// number had no name, so that object is left on no net.
fn bind_nets(i: &mut pcb::Item, names: &[String], b: &mut pcb::Board) -> bool {
    let mut all = true;
    i.each_net(|net| {
        let Some(n) = *net else { return };
        let Some(name) = names.get(n.0 as usize) else {
            (*net, all) = (None, false);
            return;
        };
        *net = Some(b.net(name).unwrap_or_else(|| {
            b.nets.push(pcb::Net { name: name.clone() });
            pcb::NetId(b.nets.len() as u32 - 1)
        }));
    });
    all
}

pub(super) fn collect(s: &Session, items: &[Sel]) -> Result<Clip> {
    let mut clip = Clip { kind: String::new(), at: Point::ZERO, sheet_items: vec![], board_items: vec![], components: vec![], keepout_kinds: vec![], nets: vec![], source: None, last_copper: None };
    let mut bounds = Rect::EMPTY;
    for &sel in items {
        let kind = match sel {
            Sel::Sheet { .. } => "sheet",
            Sel::Board { .. } | Sel::Part { .. } => "board",
        };
        if clip.kind.is_empty() {
            clip.kind = kind.into();
            clip.source = match sel {
                Sel::Sheet { sheet, .. } => s.project.sheets.get(sheet).map(|x| x.id),
                Sel::Board { board, .. } | Sel::Part { board, .. } => s.project.boards.get(board).map(|x| x.id),
            };
        } else if clip.kind != kind {
            return Err(Error::Refused("the selection mixes schematic and board objects; copy them one editor at a time".into()));
        }
        match sel {
            Sel::Sheet { sheet, id } => {
                let sh = s.project.sheets.get(sheet).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no sheet {sheet}")))?;
                clip.sheet_items.push((**sh.items.iter().find(|i| i.id == Id(id)).ok_or_else(|| Error::Refused(format!("no item {id} on sheet {sheet}")))?).clone());
            }
            Sel::Board { board, id } => {
                let b = s.project.boards.get(board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {board}")))?;
                if let Some(a) = super::array(s, sel) {
                    return Err(Error::Refused(format!("the array of {} cannot be copied: add rows or columns to it, or place another with pcb.place.embedded_board", a.child)));
                }
                clip.last_copper = Some(b.stack.copper_count().max(2) as u8 - 1);
                if let Some(c) = b.components.iter().find(|c| c.id == Id(id)) {
                    let mut c = (**c).clone();
                    c.footprint.items.iter_mut().for_each(|i| name_nets(i, b, &mut clip.nets));
                    clip.keepout_kinds.extend(b.keepout_kinds.iter().filter(|k| k.owner == pcb::KeepOutOwner::Component(c.id)).cloned());
                    clip.components.push(c);
                } else {
                    let mut i = (**b.items.iter().find(|i| i.id == Id(id)).ok_or_else(|| Error::Refused(format!("no item {id} on board {board}")))?).clone();
                    name_nets(&mut i, b, &mut clip.nets);
                    clip.keepout_kinds.extend(b.kept_out(None, i.id).map(|kinds| pcb::KeepOutKinds { id: i.id, kinds: kinds.to_vec(), owner: pcb::KeepOutOwner::Board }));
                    clip.board_items.push(i);
                }
            }
            Sel::Part { board, id, item } => {
                let (c, i) = super::part_item(s, board, id, item)?;
                return Err(super::owned(c, &i.kind));
            }
        }
        if let Some(r) = extent(s, sel) {
            bounds = bounds.union(r);
        }
    }
    if !bounds.is_empty() {
        clip.at = bounds.centre();
    }
    Ok(clip)
}

/// "R12" -> "R?": a pasted part gets a fresh designator when the design is annotated again.
pub fn unannotated(d: &str) -> String {
    format!("{}?", d.trim_end_matches('?').trim_end_matches(|c: char| c.is_ascii_digit()))
}

/// Give a board part a new designator, with its silkscreen text that showed the old one.
pub(super) fn rename(c: &mut pcb::Component, new: String) {
    for i in &mut c.footprint.items {
        if let pcb::Kind::Text(t) = &mut i.kind
            && t.text == c.designator
        {
            t.text = new.clone();
        }
    }
    c.designator = new;
}

/// Move a board clipboard's copper layers onto `b`'s stack: its bottom copper to `b`'s bottom
/// copper, its inner layers to the same ones, refusing one `b` does not have. With `chosen`, the
/// free objects that "paste on layer" moves are left for it. Does nothing to a clipboard that
/// does not say its bottom layer.
pub(super) fn onto_stack(clip: &mut Clip, b: &pcb::Board, chosen: bool) -> Result<()> {
    let Some(from) = clip.last_copper.take() else { return Ok(()) };
    let to = b.stack.copper_count().max(2) as u8 - 1;
    let has: Vec<pcb::Layer> = b.stack.layers.iter().filter(|l| matches!(l.kind, pcb::StackKind::Signal | pcb::StackKind::Plane)).filter_map(|l| l.layer).collect();
    let free = clip.board_items.iter_mut().filter(|i| !chosen || matches!(i.kind, pcb::Kind::Via(_) | pcb::Kind::Pad(_)));
    for i in free.chain(clip.components.iter_mut().flat_map(|c| &mut c.footprint.items)) {
        for l in i.kind.layers_mut() {
            let pcb::Layer::Copper(k) = *l else { continue };
            if k == from {
                *l = pcb::Layer::Copper(to);
            } else if k != 0 && (k >= to || !has.is_empty() && !has.contains(l)) {
                return Err(Error::Refused(format!("the clipboard has copper on inner layer {k}, which this board does not have: add the layer (pcb.stackup), leave those objects out of the copy, or paste them onto one layer (edit.paste_special with `layer`)")));
            }
        }
    }
    Ok(())
}

/// The offset from `from` to `to`, or a refusal when it is beyond the coordinate range.
pub(super) fn shift(to: Point, from: Point) -> Result<Point> {
    match (to.x.checked_sub(from.x), to.y.checked_sub(from.y)) {
        (Some(x), Some(y)) => Ok(pt(x, y)),
        _ => Err(Error::Refused("the paste point and the clipboard's `at` are beyond the coordinate range; give `at` nearer the clipboard's reference point".into())),
    }
}

/// Add the clipboard's objects to sheet or board `target`, moved by `delta`. Returns them, and a
/// warning when some had to be left on no net.
pub(super) fn insert(s: &mut Session, mut clip: Clip, delta: Point, target: usize) -> Result<(Vec<Sel>, Option<&'static str>)> {
    if clip.kind == "board" {
        if s.project.boards.get(target).is_none() {
            return Err(Error::Refused(format!("no board {target} to paste on (pcb.board.add first, or give `board`)")));
        }
        onto_stack(&mut clip, board_mut(s, target)?, false)?;
    } else if clip.kind == "sheet" {
        if s.project.sheets.get(target).is_none() {
            return Err(Error::Refused(format!("no sheet {target} to paste on (sch.sheet.add first, or give `sheet`)")));
        }
    } else {
        return Err(Error::Refused(format!("this is not a CopperCraft clipboard (kind `{}`); use the JSON edit.copy returned", clip.kind)));
    }
    let mut out = vec![];
    let mut named = true;
    match clip.kind.as_str() {
        "sheet" => {
            for mut item in clip.sheet_items {
                item.id = s.project.new_id();
                item.origin = None;
                if let sch::Kind::Component(c) = &mut item.kind {
                    c.designator = unannotated(&c.designator);
                    c.unique_id.clear();
                }
                out.push(Sel::Sheet { sheet: target, id: item.id.0 });
                sheet_mut(s, target)?.items.push(item.into());
            }
        }
        "board" => {
            for mut item in clip.board_items {
                let kinds = pcb::KeepOutKinds::find(&clip.keepout_kinds, None, item.id).map(<[_]>::to_vec);
                item.id = s.project.new_id();
                if let Some(kinds) = kinds {
                    board_mut(s, target)?.keepout_kinds.push(pcb::KeepOutKinds { id: item.id, kinds, owner: pcb::KeepOutOwner::Board });
                }
                item.origin = None;
                if let pcb::Kind::Pour(p) = &mut item.kind {
                    let wanted = p.name.clone();
                    p.name = super::pour::free_name(board_mut(s, target)?, &wanted);
                }
                named &= bind_nets(&mut item, &clip.nets, board_mut(s, target)?);
                out.push(Sel::Board { board: target, id: item.id.0 });
                board_mut(s, target)?.items.push(item.into());
            }
            for mut c in clip.components {
                let was = pcb::KeepOutOwner::Component(c.id);
                c.id = s.project.new_id();
                let mut kinds: Vec<_> = clip.keepout_kinds.iter().filter(|k| k.owner == was).map(|k| pcb::KeepOutKinds { owner: pcb::KeepOutOwner::Component(c.id), ..k.clone() }).collect();
                c.origin = None;
                c.locked = false;
                let new = unannotated(&c.designator);
                rename(&mut c, new);
                super::silk::callout::strip(&mut c);
                let was: Vec<_> = c.footprint.items.iter().map(|i| i.id).collect();
                s.project.own_items(&mut c.footprint);
                pcb::KeepOutKinds::follow(&mut kinds, c.id, &was, &c.footprint.items);
                let b = board_mut(s, target)?;
                b.keepout_kinds.extend(kinds);
                for i in &mut c.footprint.items {
                    named &= bind_nets(i, &clip.nets, b);
                }
                c.unique_id.clear();
                c.part.clear();
                out.push(Sel::Board { board: target, id: c.id.0 });
                board_mut(s, target)?.components.push(c.into());
            }
        }
        _ => unreachable!(),
    }
    let out_of_range = std::cell::Cell::new(false);
    let translate = |p: Point| {
        if let (Some(x), Some(y)) = (p.x.checked_add(delta.x), p.y.checked_add(delta.y)) {
            pt(x, y)
        } else {
            out_of_range.set(true);
            p
        }
    };
    for &sel in &out {
        match transform(s, sel, &translate, 0.0) {
            // Fills cannot rotate yet; a move never rotates, so this is only a guard.
            Ok(()) | Err(Error::Soon(_)) => {}
            Err(e) => return Err(e),
        }
        if out_of_range.get() {
            return Err(Error::Refused("the pasted object goes beyond the coordinate range; move the paste point or reduce the array step".into()));
        }
    }
    Ok((out, (!named).then_some("the clipboard does not name its nets, so copper is pasted on no net: copy it again, or set the nets")))
}

/// Where a pasted clipboard goes: the sheet or board given, else the one it was copied from when
/// that is here, else the first.
pub(super) fn place_on(s: &Session, clip: &Clip, sheet: Option<usize>, board: Option<usize>) -> usize {
    let chosen = if clip.kind == "board" { board } else { sheet };
    chosen.or_else(|| clip.source.and_then(|id| if clip.kind == "board" { s.project.boards.iter().position(|b| b.id == id) } else { s.project.sheets.iter().position(|x| x.id == id) })).unwrap_or(0)
}

/// A paste command's reply, with `insert`'s warning when there is one.
pub(super) fn pasted(mut reply: Value, warning: Option<&str>) -> Value {
    if let Some(w) = warning {
        reply["warnings"] = json!([w]);
    }
    reply
}

fn index_of(sels: &[Sel]) -> usize {
    match sels.first() {
        Some(Sel::Sheet { sheet, .. }) => *sheet,
        Some(Sel::Board { board, .. } | Sel::Part { board, .. }) => *board,
        None => 0,
    }
}

cmd!(EDIT_COPY, "edit.copy", "Copy", "Copy `items` (or the selection) and return the clipboard JSON. Nothing in the design changes.", edits: false, effect: Reads,
    example: json!({"items": [{"in": "sheet", "sheet": 0, "id": 12}]}),
    run: |s, v| {
        let items = targets(s, params("edit.copy", v)?)?;
        let clip = collect(s, &super::bare::with_openings(s, items.clone()))?;
        Ok(json!({"count": items.len(), "clipboard": clip}))
    });

cmd!(EDIT_PASTE, "edit.paste", "Paste", "Paste a clipboard from edit.copy so its middle lands on `at`. Everything gets a new id and the new objects become the selection. Schematic parts get the designator `R?` (annotate again); board footprints lose their schematic link and come out unlocked; nets are kept by name, and added to the board if it has not got them. A copied pour keeps its name where the board has no pour of that name, and otherwise takes the next free `Polygon N`. Goes to the sheet or board the objects came from unless `sheet` or `board` says otherwise. With `inline` true a two-pin part that lands on a wire with both pins sits in line with it, as in sch.place.part, and `wires_split` says which wire was cut.", edits: true,
    example: json!({"clipboard": {"kind": "sheet", "at": [0, 0], "sheet_items": []}, "at": ["2000mil", "1000mil"], "sheet": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { clipboard: Value, at: P, sheet: Option<usize>, board: Option<usize>, #[serde(default)] inline: bool }
        let a: A = params("edit.paste", v)?;
        // `edit.copy`'s whole reply is accepted as well as its `clipboard` field.
        let raw = a.clipboard.get("clipboard").cloned().unwrap_or(a.clipboard);
        let clip: Clip = params("edit.paste", raw)?;
        let target = place_on(s, &clip, a.sheet, a.board);
        let delta = shift(a.at.pt(), clip.at)?;
        let before = s.project.clone();
        let (new, warning) = insert(s, clip, delta, target)?;
        s.selection = new.clone();
        let mut out = pasted(json!({"pasted": new.len(), "items": new}), warning);
        super::inline::landed(s, &before, &new, a.inline, &mut out)?;
        Ok(out)
    });

cmd!(EDIT_DUPLICATE, "edit.duplicate", "Duplicate", "Copy `items` (or the selection) and paste the copy `offset` away (default 100mil right and down). The copies become the selection. A copied pour takes the next free `Polygon N` where its name is already in use on the board. With `inline` true a two-pin part that lands on a wire with both pins sits in line with it, as in sch.place.part, and `wires_split` says which wire was cut.", edits: true,
    example: json!({"offset": ["100mil", "-100mil"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(flatten)] t: Targets, offset: Option<P>, #[serde(default)] inline: bool }
        let a: A = params("edit.duplicate", v)?;
        let items = targets(s, a.t)?;
        let clip = collect(s, &super::bare::with_openings(s, items.clone()))?;
        let delta = a.offset.map(P::pt).unwrap_or(pt(25_400 * 100, -25_400 * 100));
        let before = s.project.clone();
        let (new, _) = insert(s, clip, delta, index_of(&items))?;
        s.selection = new.clone();
        let mut out = json!({"duplicated": new.len(), "items": new});
        super::inline::landed(s, &before, &new, a.inline, &mut out)?;
        Ok(out)
    });

/// The box an object fills, for aligning. A board part is its footprint without its designator
/// and comment (as Altium aligns), board text its strokes; schematic parts and text their anchor.
pub(super) fn extent(s: &Session, sel: Sel) -> Option<Rect> {
    let at = anchor(s, sel)?;
    let pts = |v: &[Point]| v.iter().copied().collect::<Rect>();
    match sel {
        Sel::Sheet { sheet, id } => {
            let item = s.project.sheets.get(sheet)?.items.iter().find(|i| i.id == Id(id))?;
            Some(match &item.kind {
                sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } => pts(points),
                sch::Kind::BusEntry { a, b } => pts(&[*a, *b]),
                _ => Rect::new(at, at),
            })
        }
        Sel::Board { board, id } => {
            let b = s.project.boards.get(board)?;
            if let Some(c) = b.components.iter().find(|c| c.id == Id(id)) {
                return Some(super::align::body_box(c));
            }
            if let Some(a) = super::array(s, sel) {
                return Some(coppercraft_model::panel::array_box(&s.project, a));
            }
            let Some(item) = b.items.iter().find(|i| i.id == Id(id)) else { return Some(Rect::new(at, at)) };
            Some(kind_box(&item.kind))
        }
        Sel::Part { board, id, item } => super::part_kind(s, board, id, item).ok().map(|k| kind_box(&k)),
    }
}

/// The box one board object fills.
pub(super) fn kind_box(k: &pcb::Kind) -> Rect {
    coppercraft_model::outline::kind_box(k, &super::align::board_text_box)
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
enum Mode {
    #[serde(rename = "left")]
    Left,
    #[serde(rename = "right")]
    Right,
    #[serde(rename = "top")]
    Top,
    #[serde(rename = "bottom")]
    Bottom,
    #[serde(rename = "hcenter")]
    HCentre,
    #[serde(rename = "vcenter")]
    VCentre,
    #[serde(rename = "distribute_h")]
    DistributeH,
    #[serde(rename = "distribute_v")]
    DistributeV,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AlignTo {
    Point(P),
    Item(Sel),
}

/// Whether `sel` is the reference object `r`: the same object, or a part and one of its own items.
fn same_object(sel: Sel, r: Sel) -> bool {
    sel == r || match (sel, r) {
        (Sel::Board { board, id }, Sel::Part { board: b, id: i, .. }) | (Sel::Part { board: b, id: i, .. }, Sel::Board { board, id }) => board == b && id == i,
        _ => false,
    }
}

cmd!(EDIT_ALIGN, "edit.align", "Align", "Line up `items` (or the selection). `mode` is left, right, top, bottom, hcenter (same vertical centre line), vcenter (same horizontal centre line), distribute_h or distribute_v (equal gaps between the objects' edges, the two end objects stay put; needs 3 or more). For hcenter and vcenter, `to` gives the reference point as [x, y] or an item, and then one object is enough; the reference object stays put. Board objects use their real extent: a part its footprint box without the designator and comment; schematic parts and text use their anchor point.", edits: true,
    example: json!({"mode": "left"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(flatten)] t: Targets, mode: Mode, to: Option<AlignTo> }
        let a: A = params("edit.align", v)?;
        if a.to.is_some() && !matches!(a.mode, Mode::HCentre | Mode::VCentre) {
            return Err(Error::Refused("align `to` works only with hcenter and vcenter".into()));
        }
        let items = targets(s, a.t)?;
        let (ref_sel, to) = match a.to {
            None => (None, None),
            Some(AlignTo::Point(p)) => (None, Some(p.pt())),
            Some(AlignTo::Item(sel)) => {
                let c = extent(s, sel).map(|r| r.centre()).ok_or_else(|| Error::Refused("the object named by `to` is not in the design; give an item or [x, y]".into()))?;
                (Some(sel), Some(c))
            }
        };
        let moving: Vec<Sel> = items.iter().copied().filter(|&sel| ref_sel.is_none_or(|r| !same_object(sel, r))).collect();
        super::drag::refuse_locked(s, &moving)?;
        let boxes: Vec<(Sel, Rect)> = moving.iter().filter_map(|&sel| extent(s, sel).map(|r| (sel, r))).collect();
        if to.is_some() && boxes.is_empty() {
            return Err(Error::Refused("only the reference object is selected; select what should line up with it".into()));
        }
        if to.is_none() && boxes.len() < 2 {
            return Err(Error::Refused("align needs two or more objects; select more first".into()));
        }
        let all = boxes.iter().fold(Rect::EMPTY, |acc, (_, r)| acc.union(*r));
        let mut moves: Vec<(Sel, Point)> = vec![];
        match a.mode {
            Mode::DistributeH | Mode::DistributeV => {
                if boxes.len() < 3 {
                    return Err(Error::Refused("distribute needs three or more objects".into()));
                }
                let horiz = a.mode == Mode::DistributeH;
                let (lo, hi) = (|r: &Rect| if horiz { r.min.x } else { r.min.y }, |r: &Rect| if horiz { r.max.x } else { r.max.y });
                let mut b = boxes;
                b.sort_by_key(|(_, r)| lo(r));
                // Equal gaps between edges (as Altium does), so mixed sizes space visibly evenly.
                let span = hi(&b[b.len() - 1].1) - lo(&b[0].1);
                let sizes: i64 = b.iter().map(|(_, r)| hi(r) - lo(r)).sum();
                let gaps = b.len() as i64 - 1;
                let mut at = lo(&b[0].1);
                for (i, (sel, r)) in b.iter().enumerate() {
                    let want = at;
                    let d = if i as i64 == gaps { hi(&b[b.len() - 1].1) - (want + hi(r) - lo(r)) } else { want - lo(r) };
                    at = want + (hi(r) - lo(r)) + (span - sizes) / gaps;
                    moves.push((*sel, if horiz { pt(d, 0) } else { pt(0, d) }));
                }
            }
            m => {
                let centre = to.unwrap_or_else(|| all.centre());
                for (sel, r) in &boxes {
                    let d = match m {
                        Mode::Left => pt(all.min.x - r.min.x, 0),
                        Mode::Right => pt(all.max.x - r.max.x, 0),
                        Mode::Bottom => pt(0, all.min.y - r.min.y),
                        Mode::Top => pt(0, all.max.y - r.max.y),
                        Mode::HCentre => pt(centre.x - r.centre().x, 0),
                        _ => pt(0, centre.y - r.centre().y),
                    };
                    moves.push((*sel, d));
                }
            }
        }
        let mut n = 0;
        for (sel, d) in moves.into_iter().filter(|(_, d)| *d != Point::ZERO) {
            transform(s, sel, &|p| p + d, 0.0)?;
            n += 1;
        }
        Ok(json!({"moved": n}))
    });

cmd!(EDIT_SPACING, "edit.spacing", "Set Spacing", "Change the gaps between `items` (or the selection) along one axis, as Increase and Decrease Horizontal and Vertical Spacing do. `axis` is \"h\" (left to right) or \"v\" (bottom to top); `mode` is `increase` or `decrease` (every gap grows or shrinks by `step`, default 0.25 mm; the first object stays put and the rest move) or `equal` (same as distribute). A locked part makes it refuse. Needs two or more objects.", edits: true,
    example: json!({"axis": "h", "mode": "increase", "step": "0.5mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(flatten)] t: Targets, axis: String, mode: String, step: Option<Len> }
        let a: A = params("edit.spacing", v)?;
        let horiz = match a.axis.as_str() {
            "h" | "horizontal" => true,
            "v" | "vertical" => false,
            other => return Err(Error::Refused(format!("axis `{other}` is not h or v"))),
        };
        if a.mode == "equal" {
            let mut p = serde_json::Map::new();
            p.insert("mode".into(), json!(if horiz { "distribute_h" } else { "distribute_v" }));
            if let Some(items) = &a.t.items {
                p.insert("items".into(), json!(items));
            }
            return s.run("edit.align", Value::Object(p));
        }
        let sign = match a.mode.as_str() {
            "increase" => 1,
            "decrease" => -1,
            other => return Err(Error::Refused(format!("mode `{other}` is not increase, decrease or equal"))),
        };
        let step = a.step.map_or(coppercraft_model::geom::mm(0.25), |l| l.0);
        if step <= 0 {
            return Err(Error::Refused("step must be more than 0 (for example \"0.5mm\" or \"10mil\")".into()));
        }
        let items = targets(s, a.t)?;
        super::drag::refuse_locked(s, &items)?;
        let mut boxes: Vec<(Sel, Rect)> = items.iter().filter_map(|&sel| extent(s, sel).map(|r| (sel, r))).collect();
        if boxes.len() < 2 {
            return Err(Error::Refused("spacing needs two or more objects; select more first".into()));
        }
        boxes.sort_by_key(|(_, r)| if horiz { r.min.x } else { r.min.y });
        let mut n = 0;
        for (i, (sel, _)) in boxes.iter().enumerate().skip(1) {
            let d = sign * step * i as i64;
            transform(s, *sel, &|p| if horiz { p + pt(d, 0) } else { p + pt(0, d) }, 0.0)?;
            n += 1;
        }
        Ok(json!({"moved": n, "step": step * sign}))
    });

cmd!(EDIT_MIRROR, "edit.mirror", "Mirror", "Flip `items` (or the selection) about `about`, or in place, about the middle of the selection. `axis` \"x\" swaps left and right, \"y\" swaps top and bottom. Schematic parts also flip their symbol and take their texts, kept readable, to their mirror image, and sheet symbols and harness connectors take their entries to the matching edges. A placed board part cannot be mirrored (the command changes nothing): flip it to the other side with pcb.flip or rotate it.", edits: true,
    example: json!({"axis": "x"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(flatten)] t: Targets, axis: String, about: Option<P> }
        let a: A = params("edit.mirror", v)?;
        let horiz = match a.axis.as_str() {
            "x" => true,
            "y" => false,
            other => return Err(Error::Refused(format!("axis `{other}` is not x or y (x swaps left and right)"))),
        };
        let items = targets(s, a.t)?;
        super::drag::refuse_locked(s, &items)?;
        let c = match a.about {
            Some(p) => p.pt(),
            None => super::turn_point(s, &items, super::turn::SHEET_GRID, true).unwrap_or_default(),
        };
        let f = move |p: Point| if horiz { pt(2 * c.x - p.x, p.y) } else { pt(p.x, 2 * c.y - p.y) };
        for sel in super::bare::with_openings(s, items.clone()) {
            reflect(s, sel, &f, horiz)?;
        }
        Ok(json!({"mirrored": items.len()}))
    });

cmd!(PCB_SELECT_CONNECTED, "pcb.select_connected", "Select Connected Copper", "Select every track, arc, via, pad, pour, region and fill on the same net as `item` (or the one selected object). The object must have a net.", edits: false, effect: Selects,
    example: json!({"item": {"in": "board", "board": 0, "id": 40}}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { item: Option<Sel> }
        let a: A = params("pcb.select_connected", v)?;
        let item = match a.item.or_else(|| s.selection.first().copied()) {
            Some(i) => i,
            None => return Err(Error::Refused("nothing to start from: pass `item` or select a track first".into())),
        };
        let Sel::Board { board, id } = item else { return Err(Error::Refused("select connected copper works on a board object".into())) };
        let b = s.project.boards.get(board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {board}")))?;
        let net_of = |i: &pcb::Item| match &i.kind {
            pcb::Kind::Pad(p) => i.net.or(p.net),
            _ => i.net,
        };
        let net = b.items.iter().find(|i| i.id == Id(id)).and_then(|i| net_of(i)).ok_or_else(|| Error::Refused(format!("object {id} is not on a net (route it or assign a net first)")))?;
        let copper = |k: &pcb::Kind| matches!(k, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Via(_) | pcb::Kind::Pad(_) | pcb::Kind::Pour(_) | pcb::Kind::Region { .. } | pcb::Kind::Fill { .. });
        let sel: Vec<Sel> = b.items.iter().filter(|i| copper(&i.kind) && net_of(i) == Some(net)).map(|i| Sel::Board { board, id: i.id.0 }).collect();
        s.selection = sel.clone();
        Ok(json!({"selected": sel.len(), "items": sel}))
    });

#[cfg(test)]
mod tests {
    use crate::{Sel, Session};
    use coppercraft_model::geom::{Rect, pt};
    use coppercraft_model::{Id, pcb, rooms, sch};
    use serde_json::{Value, json};

    fn sheet() -> (Session, Vec<Sel>) {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        let mut ids = vec![];
        for (x, y) in [(1000, 1000), (1400, 2000), (2200, 1500)] {
            let r = s.run("sch.place.wire", json!({"sheet": 0, "points": [[format!("{x}mil"), format!("{y}mil")], [format!("{}mil", x + 100), format!("{y}mil")]]})).unwrap();
            let id = r["ids"][0].as_u64().or(r["id"].as_u64()).expect("a wire id");
            ids.push(Sel::Sheet { sheet: 0, id });
        }
        (s, ids)
    }

    fn wire_x(s: &Session, sel: Sel) -> i64 {
        let Sel::Sheet { id, .. } = sel else { unreachable!() };
        match &s.project.sheets[0].items.iter().find(|i| i.id == Id(id)).unwrap().kind {
            sch::Kind::Wire { points, .. } => points[0].x,
            _ => panic!(),
        }
    }

    fn board_with(parts: &[(&str, i64, i64)]) -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        for (d, x, y) in parts {
            s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": [format!("{x}mm"), format!("{y}mm")], "designator": d})).unwrap();
        }
        s
    }

    fn at(s: &Session, d: &str) -> (i64, i64) {
        let c = s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap();
        (c.placement.at.x / 1_000_000, c.placement.at.y / 1_000_000)
    }

    #[test]
    fn arrange_by_sheet_groups_parts_into_one_room_per_sheet() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Power"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Logic"})).unwrap();
        for i in 0..4 {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{}mil", 500 + 600 * i), "1000mil"]})).unwrap();
            s.run("sch.place.part", json!({"sheet": 1, "part": "CAP-0603", "at": [format!("{}mil", 500 + 600 * i), "1000mil"]})).unwrap();
        }
        s.run("sch.tools.annotate", json!({})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "10mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        // Scramble: spread everything across the board so the groups are mixed.
        for (i, c) in s.project.boards[0].components.iter_mut().enumerate() {
            c.placement.at = pt((i as i64 % 4) * 4_000_000, (i as i64 / 4) * 4_000_000);
        }
        let r = s.run("pcb.arrange.by_sheet", json!({"board": 0})).unwrap();
        let msg = r["message"].as_str().unwrap();
        assert!(msg.starts_with("Arranged ") && msg.contains("room(s), one per sheet"), "{msg}");
        assert_eq!(r["moved"], 8);
        assert!(msg.ends_with("every part was placed"), "{msg}");
        assert_eq!(r["rooms_made"], json!(["Power", "Logic"]));
        let b = &s.project.boards[0];
        let room = |n: &str| -> Rect { rooms::rooms(b).into_iter().find(|r| r.0 == n).unwrap().1.into_iter().collect() };
        for c in &b.components {
            let name = if c.designator.starts_with('R') { "Power" } else { "Logic" };
            let r = super::extent(&s, Sel::Board { board: 0, id: c.id.0 }).unwrap();
            let room = room(name);
            assert!(r.min.x >= room.min.x && r.max.x <= room.max.x && r.min.y >= room.min.y && r.max.y <= room.max.y, "{} is outside room {name}", c.designator);
        }
        // Rooms do not overlap, and run again reuses them.
        let (p, l) = (room("Power"), room("Logic"));
        assert!(p.max.x <= l.min.x || l.max.x <= p.min.x);
        let again = s.run("pcb.arrange.by_sheet", json!({"board": 0})).unwrap();
        assert_eq!(again["rooms_made"], json!([]));
        assert_eq!(rooms::rooms(&s.project.boards[0]).len(), 2);
    }

    #[test]
    fn locked_parts_refuse_moves_and_arrange_skips_them() {
        let mut s = board_with(&[("R1", 0, 0), ("R2", 20, 7), ("R3", 40, 3), ("R4", 5, 30)]);
        // Align and distribute on the board.
        let three: Vec<Sel> = (0..3).map(|i| Sel::Board { board: 0, id: s.project.boards[0].components[i].id.0 }).collect();
        s.run("edit.align", json!({"mode": "left", "items": three})).unwrap();
        assert_eq!(at(&s, "R1").0, at(&s, "R3").0);
        s.run("pcb.lock", json!({"designators": ["R4"]})).unwrap();
        let e = s.run("pcb.component.set", json!({"designator": "R4", "x": "1mm"})).unwrap_err().to_string();
        assert!(e.contains("R4 is locked") && e.contains("pcb.unlock"), "{e}");
        let id = s.project.boards[0].components[3].id.0;
        let e = s.run("pcb.drag", json!({"items": [Sel::Board { board: 0, id }], "dx": 100, "dy": 0})).unwrap_err().to_string();
        assert!(e.contains("R4 is locked"), "{e}");
        let before = at(&s, "R4");
        let all: Vec<&str> = vec!["R1", "R2", "R3", "R4"];
        let r = s.run("pcb.arrange.within_rectangle", json!({"designators": all, "x": "10mm", "y": "10mm", "width": "10mm", "height": "10mm"})).unwrap();
        assert_eq!(r["moved"], 3);
        assert_eq!(r["skipped_locked"], json!(["R4"]));
        assert_eq!(at(&s, "R4"), before);
        for d in ["R1", "R2", "R3"] {
            let (x, y) = at(&s, d);
            assert!((9..=21).contains(&x) && (9..=21).contains(&y), "{d} at {x},{y}");
        }
        let e = s.run("pcb.arrange.within_rectangle", json!({"designators": ["R1", "R2", "R3"], "x": 0, "y": 0, "width": "1mm", "height": "1mm"})).unwrap_err().to_string();
        assert!(e.contains("do not fit"), "{e}");
        s.run("pcb.unlock", json!({"designators": ["R4"]})).unwrap();
        s.run("pcb.component.set", json!({"designator": "R4", "x": "1mm"})).unwrap();
        assert_eq!(at(&s, "R4").0, 1);
    }

    #[test]
    fn locked_copper_objects_are_set_selected_and_refuse_moves() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let track = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["5mm", 0]], "width": "0.25mm"})).unwrap()["ids"][0].as_u64().unwrap();
        let via = s.run("pcb.place.via", json!({"board": 0, "at": ["6mm", 0], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap()["id"].as_u64().unwrap();
        let arc = s.run("pcb.place.arc", json!({"board": 0, "layer": 0, "centre": ["10mm", "5mm"], "radius": "1mm", "start": 0, "end": 90, "width": "0.25mm"})).unwrap()["id"].as_u64().unwrap();
        let fill = s.run("pcb.place.fill", json!({"board": 0, "layer": 0, "a": ["12mm", 0], "b": ["14mm", "2mm"]})).unwrap()["id"].as_u64().unwrap();
        let pour = s.run("pcb.pour.add", json!({"board": 0, "layer": 0, "points": [["16mm", 0], ["20mm", 0], ["20mm", "4mm"], ["16mm", "4mm"]]})).unwrap()["id"].as_u64().unwrap();
        let ids = [track, via, arc, fill, pour];
        let items: Vec<Value> = ids.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
        let r = s.run("pcb.lock", json!({"items": items.clone()})).unwrap();
        assert_eq!(r["items"].as_array().unwrap().len(), 5, "{r}");
        for id in ids {
            assert!(s.project.boards[0].is_locked(Id(id)), "{id} is not locked");
        }
        let sel = s.run("edit.select.all_locked", json!({"board": 0, "replace": true})).unwrap();
        assert_eq!(sel["matched"], 5, "{sel}");
        let before = s.project.boards[0].items.iter().find(|i| i.id == Id(track)).unwrap().kind.clone();
        let e = s.run("edit.move", json!({"items": [items[0].clone()], "dx": "1mm", "dy": 0})).unwrap_err().to_string();
        assert!(e.contains("is locked") && e.contains("pcb.unlock") && e.contains(&format!("track {track}")), "{e}");
        assert_eq!(s.project.boards[0].items.iter().find(|i| i.id == Id(track)).unwrap().kind, before);
        let e = s.run("pcb.drag", json!({"items": [items[1].clone()], "dx": "1mm", "dy": 0})).unwrap_err().to_string();
        assert!(e.contains("is locked") && e.contains(&format!("via {via}")), "{e}");
        let e = s.run("pcb.items.set", json!({"items": [items[2].clone()], "centre": ["11mm", "5mm"]})).unwrap_err().to_string();
        assert!(e.contains("is locked") && e.contains("arc"), "{e}");
        let e = s.run("pcb.pour.set", json!({"id": pour, "points": [["16mm", 0], ["21mm", 0], ["21mm", "4mm"], ["16mm", "4mm"]]})).unwrap_err().to_string();
        assert!(e.contains("is locked") && e.contains("pour"), "{e}");
        s.run("edit.select", json!({"items": [items[0].clone()]})).unwrap();
        s.run("pcb.unlock", json!({})).unwrap();
        assert!(!s.project.boards[0].is_locked(Id(track)));
        s.run("edit.move", json!({"items": [items[0].clone()], "dx": "1mm", "dy": 0})).unwrap();
    }

    #[test]
    fn locked_tracks_are_not_cut_and_copies_and_deletes_leave_no_lock_behind() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let line = |s: &mut crate::Session, y: &str| s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, y], ["5mm", y]], "width": "0.25mm"})).unwrap()["ids"][0].as_u64().unwrap();
        let (held, free) = (line(&mut s, "0mm"), line(&mut s, "2mm"));
        let item = |id: u64| json!({"in": "board", "board": 0, "id": id});
        s.run("pcb.lock", json!({"items": [item(held)]})).unwrap();

        // Slicing leaves the locked track whole, and refuses when there is nothing else to cut.
        let e = s.run("edit.slice_tracks", json!({"board": 0, "a": ["2mm", "-1mm"], "b": ["2mm", "1mm"]})).unwrap_err().to_string();
        assert!(e.contains("is locked") && e.contains("pcb.unlock"), "{e}");
        let r = s.run("edit.slice_tracks", json!({"board": 0, "a": ["3mm", "-1mm"], "b": ["3mm", "3mm"]})).unwrap();
        assert_eq!((r["cut"].as_u64(), r["left_locked"].as_u64()), (Some(1), Some(1)), "{r}");
        assert!(r["pairs"][0][0] == free, "{r}");

        // A copy is a new object, and unlocked.
        let n = s.project.boards[0].items.len();
        s.run("edit.duplicate", json!({"items": [item(held)]})).unwrap();
        let b = &s.project.boards[0];
        assert_eq!((b.items.len(), b.locked_ids().len()), (n + 1, 1));
        assert!(b.is_locked(Id(held)));

        // Width may change while locked, and one call may unlock and move.
        s.run("pcb.items.set", json!({"items": [item(held)], "width": "0.3mm"})).unwrap();
        s.run("pcb.items.set", json!({"items": [item(held)], "locked": false, "start": [0, "-1mm"]})).unwrap();
        assert!(!s.project.boards[0].is_locked(Id(held)));

        s.run("pcb.lock", json!({"items": [item(held)]})).unwrap();
        s.run("edit.delete", json!({"items": [item(held)]})).unwrap();
        assert!(s.project.boards[0].live_locks().is_empty());
    }

    #[test]
    fn copy_paste_and_duplicate_make_fresh_objects() {
        let (mut s, ids) = sheet();
        s.run("edit.select", json!({"items": [ids[0]]})).unwrap();
        let copied = s.run("edit.copy", json!({})).unwrap();
        let n = s.project.sheets[0].items.len();
        let r = s.run("edit.paste", json!({"clipboard": copied["clipboard"], "at": ["3000mil", "3000mil"]})).unwrap();
        assert_eq!(r["pasted"], 1);
        assert_eq!(s.project.sheets[0].items.len(), n + 1);
        let new = s.selection[0];
        assert_ne!(new, ids[0]);
        // The wire was 1000..1100 mil wide: its middle (1050) moved to 3000.
        assert_eq!(wire_x(&s, new), 25_400 * 2950);
        let before = s.project.sheets[0].items.len();
        s.run("edit.duplicate", json!({"offset": ["100mil", 0]})).unwrap();
        assert_eq!(s.project.sheets[0].items.len(), before + 1);
        assert!(s.run("edit.paste", json!({"clipboard": {"kind": "nope", "at": [0, 0]}, "at": [0, 0]})).is_err());
        s.undo();
        assert_eq!(s.project.sheets[0].items.len(), before);
    }

    #[test]
    fn paste_goes_back_to_the_sheet_or_board_it_copied_from() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "B"})).unwrap();
        let id = s.run("sch.place.net_label", json!({"sheet": 1, "at": ["1000mil", "1000mil"], "text": "A"})).unwrap()["id"].as_u64().unwrap();
        let clip = s.run("edit.copy", json!({"items": [{"in": "sheet", "sheet": 1, "id": id}]})).unwrap()["clipboard"].clone();
        s.run("edit.paste", json!({"clipboard": clip, "at": ["2000mil", "2000mil"]})).unwrap();
        assert_eq!((s.project.sheets[0].items.len(), s.project.sheets[1].items.len()), (0, 2));
        assert_eq!(s.selection, vec![Sel::Sheet { sheet: 1, id: s.project.sheets[1].items[1].id.0 }]);
        s.run("edit.paste", json!({"clipboard": clip, "at": ["3000mil", "3000mil"], "sheet": 0})).unwrap();
        assert_eq!((s.project.sheets[0].items.len(), s.project.sheets[1].items.len()), (1, 2), "an explicit sheet still wins");

        s.run("pcb.board.add", json!({"name": "One"})).unwrap();
        s.run("pcb.board.add", json!({"name": "Two"})).unwrap();
        let via = s.run("pcb.place.via", json!({"board": 1, "at": ["10mm", "10mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap()["id"].as_u64().unwrap();
        let clip = s.run("edit.copy", json!({"items": [{"in": "board", "board": 1, "id": via}]})).unwrap()["clipboard"].clone();
        s.run("edit.paste", json!({"clipboard": clip, "at": ["20mm", "20mm"]})).unwrap();
        assert_eq!((s.project.boards[0].items.len(), s.project.boards[1].items.len()), (0, 2));
        s.run("edit.paste_array", json!({"clipboard": clip, "at": ["30mm", "30mm"], "count": 1})).unwrap();
        s.run("edit.paste_special", json!({"clipboard": clip, "at": ["40mm", "40mm"]})).unwrap();
        assert_eq!((s.project.boards[0].items.len(), s.project.boards[1].items.len()), (0, 4), "Paste Array and Paste Special use the same sheet or board");
    }

    #[test]
    fn paste_goes_back_to_its_sheet_after_another_is_removed() {
        let mut s = crate::session();
        for name in ["A", "B", "C"] {
            s.run("sch.sheet.add", json!({"name": name})).unwrap();
        }
        let id = s.run("sch.place.net_label", json!({"sheet": 1, "at": ["1000mil", "1000mil"], "text": "B"})).unwrap()["id"].as_u64().unwrap();
        let clip = s.run("edit.copy", json!({"items": [{"in": "sheet", "sheet": 1, "id": id}]})).unwrap()["clipboard"].clone();
        s.run("sch.sheet.remove", json!({"sheet": 0})).unwrap();
        s.run("edit.paste", json!({"clipboard": clip, "at": ["2000mil", "2000mil"]})).unwrap();
        assert_eq!(s.project.sheets.iter().map(|x| x.items.len()).collect::<Vec<_>>(), [2, 0], "B got the copy, C did not");
        assert_eq!(s.selection, vec![Sel::Sheet { sheet: 0, id: s.project.sheets[0].items[1].id.0 }]);
    }

    #[test]
    fn pasted_parts_lose_their_designator_and_link() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let r = s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": [0, 0], "designator": "R7"})).unwrap();
        let sel = Sel::Board { board: 0, id: r["id"].as_u64().unwrap() };
        s.project.boards[0].components[0].unique_id = "LINKED".into();
        s.run("edit.select", json!({"items": [sel]})).unwrap();
        s.run("edit.duplicate", json!({})).unwrap();
        let c = &s.project.boards[0].components[1];
        assert_eq!((c.designator.as_str(), c.unique_id.as_str()), ("R?", ""));
    }

    #[test]
    fn locked_parts_duplicate_and_paste_as_unlocked_copies() {
        let mut s = board_with(&[("R1", 10, 5)]);
        s.run("pcb.lock", json!({"designators": ["R1"]})).unwrap();
        let id = s.project.boards[0].components[0].id.0;
        let item = || json!({"in": "board", "board": 0, "id": id});
        s.run("edit.select", json!({"items": [item()]})).unwrap();
        let r = s.run("edit.duplicate", json!({"offset": ["10mm", "0mm"]})).unwrap();
        assert_eq!(r["duplicated"], 1, "{r}");
        let b = &s.project.boards[0];
        assert_eq!(b.components.len(), 2);
        assert!(b.components[0].locked, "the original stays locked");
        let copy = b.components.iter().find(|c| c.id.0 != id).unwrap();
        assert_eq!((copy.designator.as_str(), copy.locked), ("R?", false));
        assert_eq!((copy.placement.at.x, copy.placement.at.y), (20_000_000, 5_000_000));
        let clip = s.run("edit.copy", json!({"items": [item()]})).unwrap()["clipboard"].clone();
        assert_eq!(s.run("edit.paste", json!({"clipboard": clip, "at": ["30mm", "5mm"]})).unwrap()["pasted"], 1);
        assert_eq!(s.run("edit.paste_special", json!({"clipboard": clip, "at": ["40mm", "5mm"]})).unwrap()["pasted"], 1);
        assert_eq!(s.project.boards[0].components.len(), 4);
        assert!(s.project.boards[0].components.iter().filter(|c| c.id.0 != id).all(|c| !c.locked));
    }

    /// Copies of a part share its footprint's item ids: each still has what its keepout keeps out.
    #[test]
    fn copies_of_a_part_keep_what_its_keepout_keeps_out() {
        use coppercraft_model::pcb::{self, KeepOutKinds, KeepOutOwner, KeptOut};
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let id = s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [0, 0], "designator": "R1"})).unwrap()["id"].as_u64().unwrap();
        let area = s.project.new_id();
        let b = &mut s.project.boards[0];
        let kind = pcb::Kind::Region { layer: pcb::Layer::Copper(0), polygon: Default::default(), kind: pcb::RegionKind::KeepOut };
        b.components[0].footprint.items.push(pcb::Item { id: area, origin: None, net: None, kind });
        b.keepout_kinds.push(KeepOutKinds { id: area, kinds: vec![KeptOut::Via], owner: KeepOutOwner::Component(Id(id)) });
        s.run("edit.duplicate", json!({"items": [{"in": "board", "board": 0, "id": id}], "offset": ["10mm", "0mm"]})).unwrap();
        let clip = s.run("edit.copy", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap()["clipboard"].clone();
        s.run("edit.paste", json!({"clipboard": clip, "at": ["30mm", "5mm"]})).unwrap();
        let kept = |s: &Session| {
            let b = &s.project.boards[0];
            b.components.iter().map(|c| c.footprint.items.iter().find(|i| i.is_keepout()).and_then(|i| b.kept_out(Some(c.id), i.id)).map(<[_]>::to_vec)).collect::<Vec<_>>()
        };
        assert_eq!(kept(&s), vec![Some(vec![KeptOut::Via]); 3]);
        // A deleted part takes its entry with it.
        s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap();
        assert_eq!((kept(&s).len(), s.project.boards[0].keepout_kinds.len()), (2, 2));
    }

    #[test]
    fn align_and_distribute() {
        let (mut s, ids) = sheet();
        s.run("edit.align", json!({"items": ids, "mode": "left"})).unwrap();
        assert!(ids.iter().all(|&i| wire_x(&s, i) == 25_400 * 1000));
        let (mut s, ids) = sheet();
        s.run("edit.align", json!({"items": ids, "mode": "distribute_h"})).unwrap();
        let xs: Vec<i64> = ids.iter().map(|&i| wire_x(&s, i)).collect();
        assert_eq!(xs[1] - xs[0], xs[2] - xs[1]);
        assert!(s.run("edit.align", json!({"items": [ids[0]], "mode": "left"})).is_err());
        assert!(s.run("edit.align", json!({"items": ids, "mode": "sideways"})).is_err());
    }

    #[test]
    fn align_centers_take_a_reference_point_or_item() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let mm = coppercraft_model::geom::mm;
        let via = |s: &mut Session, x: i64, y: i64| -> Sel {
            let id = s.run("pcb.place.via", json!({"board": 0, "at": [x, y], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap()["id"].as_u64().unwrap();
            Sel::Board { board: 0, id }
        };
        let pos = |s: &Session, sel: Sel| -> (i64, i64) {
            let Sel::Board { id, .. } = sel else { unreachable!() };
            match &s.project.boards[0].items.iter().find(|i| i.id == Id(id)).unwrap().kind {
                pcb::Kind::Via(v) => (v.at.x, v.at.y),
                _ => panic!(),
            }
        };
        // `to` as a point, with one object selected and length strings.
        let a = via(&mut s, mm(1.0), mm(2.0));
        s.run("edit.align", json!({"items": [a], "mode": "hcenter", "to": ["10mm", 0]})).unwrap();
        assert_eq!(pos(&s, a), (mm(10.0), mm(2.0)));
        // `to` as an item outside the selection: that object is the reference and stays put.
        let b = via(&mut s, mm(20.0), mm(5.0));
        let c = via(&mut s, mm(30.0), mm(6.0));
        s.run("edit.align", json!({"items": [b], "mode": "vcenter", "to": c})).unwrap();
        assert_eq!((pos(&s, b), pos(&s, c)), ((mm(20.0), mm(6.0)), (mm(30.0), mm(6.0))));
        // `to` as an item inside the selection: it does not move and the rest lines up on it.
        let d = via(&mut s, mm(40.0), mm(7.0));
        let r = s.run("edit.align", json!({"items": [c, d], "mode": "hcenter", "to": c})).unwrap();
        assert_eq!(r["moved"], 1);
        assert_eq!((pos(&s, c), pos(&s, d)), ((mm(30.0), mm(6.0)), (mm(30.0), mm(7.0))));
        // A part's reference is the center of its footprint box, as Align measures it today.
        let mut parts = board_with(&[("R1", 0, 0), ("R2", 20, 7)]);
        let ids: Vec<Sel> = (0..2).map(|i| Sel::Board { board: 0, id: parts.project.boards[0].components[i].id.0 }).collect();
        let r1 = super::extent(&parts, ids[0]).unwrap().centre();
        parts.run("edit.align", json!({"items": ids, "mode": "vcenter", "to": ids[0]})).unwrap();
        assert_eq!(super::extent(&parts, ids[0]).unwrap().centre(), r1);
        assert_eq!(super::extent(&parts, ids[1]).unwrap().centre().y, r1.y);
        // The reference alone has nothing to line up with it.
        assert!(s.run("edit.align", json!({"items": [c], "mode": "hcenter", "to": c})).unwrap_err().to_string().contains("only the reference"));
        // The other modes refuse `to` with a plain message.
        for mode in ["left", "right", "top", "bottom", "distribute_h", "distribute_v"] {
            let e = s.run("edit.align", json!({"items": [c, d], "mode": mode, "to": c})).unwrap_err().to_string();
            assert!(e.contains("hcenter") && e.contains("vcenter"), "{mode}: {e}");
        }
    }

    #[test]
    fn spacing_grows_shrinks_and_evens_out_the_gaps() {
        let xs = |s: &Session| -> Vec<i64> {
            let mut v: Vec<i64> = s.project.boards[0].components.iter().map(|c| c.placement.at.x).collect();
            v.sort();
            v
        };
        let mm = |v: f64| coppercraft_model::geom::mm(v);
        let mut s = board_with(&[("R1", 0, 0), ("R2", 10, 4), ("R3", 30, 8)]);
        let ids: Vec<Sel> = s.project.boards[0].components.iter().map(|c| Sel::Board { board: 0, id: c.id.0 }).collect();
        s.run("edit.spacing", json!({"items": ids, "axis": "h", "mode": "increase", "step": "1mm"})).unwrap();
        assert_eq!(xs(&s), vec![mm(0.0), mm(11.0), mm(32.0)], "the first stays, the gaps grow by 1 mm each");
        s.run("edit.spacing", json!({"items": ids, "axis": "h", "mode": "decrease", "step": "1mm"})).unwrap();
        assert_eq!(xs(&s), vec![mm(0.0), mm(10.0), mm(30.0)]);
        s.run("edit.spacing", json!({"items": ids, "axis": "h", "mode": "equal"})).unwrap();
        let x = xs(&s);
        assert_eq!(x[1] - x[0], x[2] - x[1], "equal gaps after equal");
        let ys: Vec<i64> = s.project.boards[0].components.iter().map(|c| c.placement.at.y).collect();
        s.run("edit.spacing", json!({"items": ids, "axis": "v", "mode": "increase", "step": "2mm"})).unwrap();
        let after: Vec<i64> = s.project.boards[0].components.iter().map(|c| c.placement.at.y).collect();
        assert_eq!(after.iter().zip(&ys).filter(|(a, b)| a != b).count(), 2, "only the parts after the first moved");
        assert!(s.run("edit.spacing", json!({"items": [ids[0]], "axis": "h", "mode": "increase"})).is_err());
        assert!(s.run("edit.spacing", json!({"items": ids, "axis": "z", "mode": "increase"})).is_err());
        assert!(s.run("edit.spacing", json!({"items": ids, "axis": "h", "mode": "wider"})).is_err());
    }

    #[test]
    fn mirror_flips_about_the_selection_middle() {
        let (mut s, ids) = sheet();
        s.run("edit.mirror", json!({"items": [ids[0]], "axis": "x"})).unwrap();
        // A single wire mirrors about its own middle: its start swaps with its end.
        assert_eq!(wire_x(&s, ids[0]), 25_400 * 1100);
        assert!(s.run("edit.mirror", json!({"items": [ids[0]], "axis": "z"})).is_err());
    }

    #[test]
    fn mirror_reflects_board_angles_and_twice_gives_the_original() {
        use coppercraft_model::geom::{Point, pt};
        for axis in ["x", "y"] {
            let mut s = crate::session();
            s.run("pcb.board.add", json!({"name": "B"})).unwrap();
            s.run("pcb.place.arc", json!({"board": 0, "layer": "top", "centre": ["10mm", "10mm"], "radius": "2mm", "start": 20, "end": 110, "width": "0.2mm"})).unwrap();
            let ends = |s: &Session| {
                let pcb::Kind::Arc { arc, .. } = &s.project.boards[0].items[0].kind else { panic!() };
                [arc.start, arc.start + arc.sweep].map(|a| arc.centre + pt(arc.radius, 0).rotated(a))
            };
            for (i, end) in ends(&s).into_iter().enumerate() {
                let from = [format!("{}mm", 4 * i), "1mm".into()];
                s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [from, [end.x, end.y]], "width": "0.2mm"})).unwrap();
            }
            s.run("pcb.place.fill", json!({"board": 0, "a": ["1mm", "3mm"], "b": ["5mm", "4mm"]})).unwrap();
            s.run("pcb.place.pad", json!({"board": 0, "at": ["3mm", "6mm"], "size": ["2mm", "1mm"], "shape": "rect", "name": "1"})).unwrap();
            s.run("pcb.place.dimension", json!({"board": 0, "a": [0, 0], "b": ["25mm", "3mm"], "direction": "horizontal"})).unwrap();
            for i in &mut s.project.boards[0].items {
                match &mut i.kind {
                    pcb::Kind::Fill { angle, .. } => *angle = 30.0,
                    pcb::Kind::Pad(p) => p.angle = 30.0,
                    pcb::Kind::Dimension(d) => d.angle = 30.0,
                    _ => {}
                }
            }
            let before = s.project.boards[0].clone();
            let corners = |s: &Session| -> Vec<Point> {
                let p = s.project.boards[0].items.iter().find_map(|i| match &i.kind { pcb::Kind::Pad(p) => Some(p), _ => None }).unwrap();
                [(1, 1), (-1, 1), (-1, -1), (1, -1)].into_iter().map(|(x, y)| p.at + pt(x * p.size.x / 2, y * p.size.y / 2).rotated(p.angle)).collect()
            };
            let outline = corners(&s);
            let value = |s: &Session| s.project.boards[0].items.iter().find_map(|i| match &i.kind { pcb::Kind::Dimension(d) => Some(d.values()[0].round()), _ => None }).unwrap();
            let measured = value(&s);
            let items: Vec<Sel> = before.items.iter().map(|i| Sel::Board { board: 0, id: i.id.0 }).collect();
            s.run("edit.mirror", json!({"items": items, "axis": axis, "about": [0, 0]})).unwrap();

            let flip = |p: Point| if axis == "x" { pt(-p.x, p.y) } else { pt(p.x, -p.y) };
            let now = ends(&s);
            let track_ends: Vec<Point> = s.project.boards[0].items.iter().filter_map(|i| match &i.kind { pcb::Kind::Track { b, .. } => Some(*b), _ => None }).collect();
            assert_eq!(track_ends.len(), 2);
            for c in corners(&s) {
                assert!(outline.iter().map(|&o| flip(o)).any(|o| (o.x - c.x).abs() <= 2 && (o.y - c.y).abs() <= 2), "{axis}: the pad does not cover its mirror image: {c:?}");
            }
            for t in track_ends {
                assert!(now.iter().any(|e| (e.x - t.x).abs() <= 2 && (e.y - t.y).abs() <= 2), "{axis}: the arc left the track at {t:?}: {now:?}");
            }
            for i in &s.project.boards[0].items {
                match &i.kind {
                    pcb::Kind::Fill { angle, .. } => assert_eq!(*angle, 330.0, "{axis}: fill"),
                    pcb::Kind::Pad(p) => assert_eq!(p.angle, 330.0, "{axis}: pad"),
                    _ => {}
                }
            }
            assert_eq!(value(&s), measured, "{axis}: a mirrored dimension measures the same");

            s.run("edit.mirror", json!({"items": items, "axis": axis, "about": [0, 0]})).unwrap();
            for (a, b) in before.items.iter().zip(&s.project.boards[0].items) {
                assert_eq!(a.kind, b.kind, "{axis}: twice gives it back");
            }
        }
    }

    #[test]
    fn mirrored_baseline_board_text_lands_on_its_mirror_image() {
        for axis in ["x", "y"] {
            let mut s = crate::session();
            s.run("pcb.board.add", json!({"name": "B"})).unwrap();
            let id = s.run("pcb.place.text", json!({"board": 0, "at": ["10mm", "10mm"], "text": "Tg", "height": "4mm", "font": "Liberation Sans"})).unwrap()["id"].as_u64().unwrap();
            if let pcb::Kind::Text(t) = &mut s.project.boards[0].items.iter_mut().find(|i| i.id.0 == id).unwrap().kind {
                t.on_baseline = true;
            }
            let box_of = |s: &Session| -> Rect { super::kind_box(&s.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap().kind) };
            let before = box_of(&s);
            s.run("edit.mirror", json!({"items": [Sel::Board { board: 0, id }], "axis": axis, "about": [0, 0]})).unwrap();
            let want = if axis == "x" { Rect::new(pt(-before.max.x, before.min.y), pt(-before.min.x, before.max.y)) } else { Rect::new(pt(before.min.x, -before.max.y), pt(before.max.x, -before.min.y)) };
            assert_eq!(box_of(&s), want, "{axis}: the mirrored text lands on its mirror image");
            s.run("edit.mirror", json!({"items": [Sel::Board { board: 0, id }], "axis": axis, "about": [0, 0]})).unwrap();
            assert_eq!(box_of(&s), before, "{axis}: twice gives it back");
        }
    }

    #[test]
    fn mirror_refuses_a_placed_part_and_changes_nothing() {
        for axis in ["x", "y"] {
            let mut s = board_with(&[("R1", 10, 5)]);
            s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["1mm", "1mm"], ["5mm", "2mm"]], "width": "0.2mm"})).unwrap();
            let before = s.project.boards[0].clone();
            let items = [Sel::Board { board: 0, id: before.items[0].id.0 }, Sel::Board { board: 0, id: before.components[0].id.0 }];
            let e = s.run("edit.mirror", json!({"items": items, "axis": axis})).unwrap_err().to_string();
            assert!(e.contains("R1 is a placed part and cannot be mirrored"), "{e}");
            assert_eq!(s.project.boards[0].items[0].kind, before.items[0].kind, "{axis}: the track stayed");
            assert_eq!(s.project.boards[0].components[0].placement, before.components[0].placement);
        }
    }

    #[test]
    fn mirroring_a_part_flips_its_text_boxes_with_it() {
        let make = || {
            let mut s = crate::session();
            s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
            let id = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "10k"})).unwrap()["id"].as_u64().unwrap();
            s.run("sch.component.set_param", json!({"designator": "R1", "name": "Tolerance", "value": "1%", "visible": true})).unwrap();
            s.run("sch.label.set", json!({"designator": "R1", "which": "comment", "at": ["1200mil", "1100mil"]})).unwrap();
            (s, id)
        };
        let boxes = |s: &Session| -> Vec<Rect> {
            let sheet = &s.project.sheets[0];
            let c = sheet.items.iter().find_map(|i| if let sch::Kind::Component(c) = &i.kind { Some(c) } else { None }).unwrap();
            let (d, k) = sch::component_labels_in(sheet, c);
            let mut all = vec![d];
            all.extend(k);
            all.extend(coppercraft_model::params::component_params(c).into_iter().map(|x| x.1));
            all.into_iter().filter(|l| !l.text.is_empty()).map(|l| sch::label_rect(&l)).collect()
        };
        const X0: i64 = 25_400_000;
        for (turn, axis) in [(0.0, "x"), (0.0, "y"), (90.0, "x"), (90.0, "y")] {
            let (mut s, id) = make();
            let item = json!([{"in": "sheet", "sheet": 0, "id": id}]);
            if turn != 0.0 {
                s.run("edit.rotate", json!({"items": item, "angle": turn, "about": ["1000mil", "1000mil"]})).unwrap();
            }
            let before = boxes(&s);
            s.run("edit.mirror", json!({"items": item, "axis": axis, "about": ["1000mil", "1000mil"]})).unwrap();
            let after = boxes(&s);
            assert_eq!(after.len(), before.len(), "{axis} at {turn}");
            for (a, b) in before.iter().zip(&after) {
                let want = if axis == "x" { Rect::new(pt(2 * X0 - a.max.x, a.min.y), pt(2 * X0 - a.min.x, a.max.y)) } else { Rect::new(pt(a.min.x, 2 * X0 - a.max.y), pt(a.max.x, 2 * X0 - a.min.y)) };
                assert_eq!(*b, want, "{axis} at {turn}: text box {a:?} became {b:?}");
            }
        }
    }

    #[test]
    fn mirror_reflects_sheet_arcs() {
        use coppercraft_model::sch::Shape;
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        s.run("sch.place.drawing_tools.arc", json!({"sheet": 0, "centre": ["1000mil", "1000mil"], "radius": "100mil", "start": 20, "end": 110})).unwrap();
        let start = |s: &Session| s.project.sheets[0].items.iter().find_map(|i| match &i.kind { sch::Kind::Shape(Shape::Arc { arc, .. }) => Some(arc.start), _ => None }).unwrap();
        let id = s.project.sheets[0].items.last().unwrap().id.0;
        for (axis, want) in [("x", 70.0), ("y", 200.0)] {
            s.run("edit.mirror", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "axis": axis})).unwrap();
            assert_eq!(start(&s), want, "{axis}");
        }
    }

    #[test]
    fn select_connected_follows_the_net() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["1mm", "1mm"], ["5mm", "1mm"]], "width": "0.2mm", "net": "GND"})).unwrap();
        s.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "1mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["1mm", "3mm"], ["5mm", "3mm"]], "width": "0.2mm", "net": "VCC"})).unwrap();
        let first = s.project.boards[0].items[0].id.0;
        let r = s.run("pcb.select_connected", json!({"item": {"in": "board", "board": 0, "id": first}})).unwrap();
        assert_eq!(r["selected"], 2);
        s.project.boards[0].items[0].net = None;
        assert!(s.run("pcb.select_connected", json!({"item": {"in": "board", "board": 0, "id": first}})).is_err());
    }

    /// Two boards whose net lists are in a different order, with GND copper of every sort on the
    /// first: a track, a via, a pour, a free pad and a part. Returns the clipboard of all of it.
    fn gnd_on_two_boards() -> (Session, Value) {
        let mut s = crate::session_with(coppercraft_model::Project::new("t"));
        for (i, nets) in [["GND", "VBUS"], ["VBUS", "GND"]].iter().enumerate() {
            s.run("pcb.board.add", json!({"name": format!("B{i}")})).unwrap();
            for (k, net) in nets.iter().enumerate() {
                s.run("pcb.place.via", json!({"board": i, "at": [format!("{}mm", 30 + k), "30mm"], "net": net, "diameter": "24mil", "hole": "12mil"})).unwrap();
            }
        }
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "net": "GND", "points": [["2mm", "2mm"], ["6mm", "2mm"]], "width": "0.25mm"})).unwrap();
        s.run("pcb.pour.add", json!({"board": 0, "layer": "bottom", "net": "GND", "points": [[0, 0], ["25mm", 0], ["25mm", "15mm"], [0, "15mm"]]})).unwrap();
        s.run("pcb.place.pad", json!({"board": 0, "at": ["12mm", "3mm"], "name": "TP1", "net": "GND", "size": ["1.6mm", "1.6mm"]})).unwrap();
        s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R1"})).unwrap();
        let gnd = s.project.boards[0].net("GND").unwrap();
        for i in &mut s.project.boards[0].components[0].footprint.items {
            if let pcb::Kind::Pad(p) = &mut i.kind {
                p.net = Some(gnd);
                i.net = Some(gnd);
            }
        }
        // Everything on the first board but its VBUS via.
        let b = &s.project.boards[0];
        let vbus = b.net("VBUS");
        let ids = b.items.iter().filter(|i| i.net != vbus).map(|i| i.id.0).chain(b.components.iter().map(|c| c.id.0));
        let all: Vec<_> = ids.map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
        let clip = s.run("edit.copy", json!({"items": all})).unwrap()["clipboard"].clone();
        (s, clip)
    }

    /// The net name in every net field of the pasted (selected) copies on `board`.
    fn pasted_nets(s: &Session, board: usize) -> Vec<Option<String>> {
        let b = &s.project.boards[board];
        let name = |n: Option<pcb::NetId>| n.map(|n| b.net_name(n).unwrap_or("?").to_string());
        let mut out = vec![];
        let mut add = |i: &pcb::Item| match &i.kind {
            pcb::Kind::Pad(p) => out.extend([name(i.net), name(p.net)]),
            pcb::Kind::Pour(p) => out.push(name(p.net)),
            pcb::Kind::Track { .. } | pcb::Kind::Via(_) => out.push(name(i.net)),
            _ => {}
        };
        for sel in &s.selection {
            let Sel::Board { id, .. } = *sel else { continue };
            b.items.iter().filter(|i| i.id.0 == id).for_each(|i| add(i));
            b.components.iter().filter(|c| c.id.0 == id).for_each(|c| c.footprint.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).for_each(|i| add(i)));
        }
        out
    }

    #[test]
    fn paste_onto_another_board_keeps_nets_by_name() {
        for (cmd, extra) in [("edit.paste", json!({})), ("edit.paste_special", json!({})), ("edit.paste_array", json!({"count": 2}))] {
            for board in [1, 0] {
                let (mut s, clip) = gnd_on_two_boards();
                let mut p = json!({"clipboard": clip, "at": ["20mm", "20mm"], "board": board});
                p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
                s.run(cmd, p).unwrap();
                let nets = pasted_nets(&s, board);
                assert!(nets.len() >= 7 && nets.iter().all(|n| n.as_deref() == Some("GND")), "{cmd} onto board {board}: {nets:?}");
            }
        }
        // A board without the net gets it.
        let (mut s, clip) = gnd_on_two_boards();
        s.run("pcb.board.add", json!({"name": "B2"})).unwrap();
        s.run("edit.paste", json!({"clipboard": clip, "at": [0, 0], "board": 2})).unwrap();
        assert!(pasted_nets(&s, 2).iter().all(|n| n.as_deref() == Some("GND")));
        assert_eq!(s.project.boards[2].nets.len(), 1);
    }

    #[test]
    fn a_clipboard_without_net_names_pastes_on_no_net_and_says_so() {
        let (mut s, mut clip) = gnd_on_two_boards();
        clip.as_object_mut().unwrap().remove("nets");
        let r = s.run("edit.paste", json!({"clipboard": clip, "at": [0, 0], "board": 1})).unwrap();
        assert!(pasted_nets(&s, 1).iter().all(Option::is_none), "{:?}", pasted_nets(&s, 1));
        assert!(r["warnings"][0].as_str().unwrap().contains("no net"), "{r}");
    }

    #[test]
    fn paste_special_without_nets_clears_pads_too() {
        let (mut s, clip) = gnd_on_two_boards();
        let r = s.run("edit.paste_special", json!({"clipboard": clip, "at": [0, 0], "board": 1, "keep_nets": false})).unwrap();
        let nets = pasted_nets(&s, 1);
        assert!(!nets.is_empty() && nets.iter().all(Option::is_none), "{nets:?}");
        assert!(r.get("warnings").is_none(), "{r}");
    }
}

/// Whether a board object can be locked.
pub(crate) fn lockable(k: &pcb::Kind) -> bool {
    matches!(k, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Via(_) | pcb::Kind::Fill { .. } | pcb::Kind::Pour(_))
}

/// Board components named by `designators`, or the selected ones.
fn parts(s: &Session, board: usize, names: &Option<Vec<String>>) -> Result<Vec<Sel>> {
    let b = s.project.boards.get(board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {board}")))?;
    match names {
        Some(n) if n.is_empty() => Err(Error::Refused("no parts named: give `designators`, or select them first".into())),
        Some(n) => n.iter().map(|d| b.components.iter().find(|c| &c.designator == d).map(|c| Sel::Board { board, id: c.id.0 }).ok_or_else(|| Error::Refused(format!("no component {d} on board {board} (inspect.list shows the designators)")))).collect(),
        None => {
            let v: Vec<Sel> = s.selection.iter().copied().filter(|x| matches!(x, Sel::Board { board: bd, id } if *bd == board && b.components.iter().any(|c| c.id.0 == *id))).collect();
            if v.is_empty() {
                return Err(Error::Refused("no parts selected; select some or pass `designators`".into()));
            }
            Ok(v)
        }
    }
}

fn set_lock(s: &mut Session, v: Value, lock: bool, id: &str) -> Result<Value> {
    #[derive(Deserialize)]
    struct A { #[serde(default)] board: usize, designators: Option<Vec<String>>, items: Option<Vec<Sel>> }
    let a: A = params(id, v)?;
    let mut sels = vec![];
    if let Some(names) = &a.designators {
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        sels.extend(names.iter().map(|d| b.components.iter().find(|c| &c.designator == d).map(|c| Sel::Board { board: a.board, id: c.id.0 }).ok_or_else(|| Error::Refused(format!("no component {d} on board {} (inspect.list shows the designators)", a.board)))).collect::<Result<Vec<_>>>()?);
    }
    if let Some(items) = &a.items {
        sels.extend(items.iter().copied());
    }
    if a.designators.is_none() && a.items.is_none() {
        sels.extend(s.selection.iter().copied().filter(|x| matches!(x, Sel::Board { board, .. } if *board == a.board)));
    }
    if sels.is_empty() {
        return Err(Error::Refused("no components or board objects selected; select some or pass `designators` or `items`".into()));
    }
    let b = board_mut(s, a.board)?;
    let (mut done, mut done_items) = (vec![], vec![]);
    let at: std::collections::HashMap<u64, usize> = b.items.iter().enumerate().map(|(i, it)| (it.id.0, i)).collect();
    for sel in sels {
        let Sel::Board { id: oid, .. } = sel else { continue };
        if let Some(c) = b.components.iter_mut().find(|c| c.id.0 == oid) {
            c.locked = lock;
            done.push(c.designator.clone());
            continue;
        }
        let Some(item) = at.get(&oid).map(|&i| &b.items[i]) else {
            return Err(Error::Refused(format!("no object {oid} on board {}", a.board)));
        };
        if !lockable(&item.kind) {
            let name = super::pcb_route::name_of(b, &coppercraft_route::ItemRef::Item(item.id));
            return Err(Error::Refused(format!("{name} cannot be locked: only tracks, arcs, vias, fills and pours can")));
        }
        done_items.push(oid);
    }
    b.set_locked_all(&done_items.iter().map(|&i| Id(i)).collect::<Vec<_>>(), lock);
    Ok(json!({"locked": lock, "parts": done, "items": done_items}))
}

cmd!(PCB_LOCK, "pcb.lock", "Lock Objects", "Lock board parts (`designators`) or board objects (`items`, or the selection): tracks, arcs, vias, fills and pours stay put until `pcb.unlock`; moves, drags, aligns and rotations refuse them, and routing leaves them alone. Use it on connectors, mounting holes and copper that must not shift.", edits: true,
    example: json!({"designators": ["J1"]}),
    run: |s, v| set_lock(s, v, true, "pcb.lock"));

cmd!(PCB_UNLOCK, "pcb.unlock", "Unlock Objects", "Unlock board parts (`designators`) or board objects (`items`, or the selection) so they can be moved and changed again.", edits: true,
    example: json!({"designators": ["J1"]}),
    run: |s, v| set_lock(s, v, false, "pcb.unlock"));

/// Pack boxes (already sorted, largest first) into rows from the top left of the rectangle at
/// (`x0`, `y0`) of `w` by `h`; the move that puts each box in its slot, or a refusal if they do not fit.
fn pack_rows(boxes: &[(Sel, Rect)], x0: i64, y0: i64, w: i64, h: i64, gap: i64) -> Result<Vec<(Sel, Point)>> {
    let (mut cx, mut cy, mut row_h) = (x0, y0 + h, 0i64);
    let mut moves = vec![];
    for (sel, r) in boxes {
        let (bw, bh) = (r.max.x - r.min.x, r.max.y - r.min.y);
        if cx > x0 && cx + bw > x0 + w {
            cx = x0;
            cy -= row_h + gap;
            row_h = 0;
        }
        if cx + bw > x0 + w || cy - bh < y0 {
            return Err(Error::Refused(format!("the parts do not fit in {}x{} mm; make the rectangle bigger or the gap smaller", w / 1_000_000, h / 1_000_000)));
        }
        moves.push((*sel, pt(cx - r.min.x, cy - bh - r.min.y)));
        cx += bw + gap;
        row_h = row_h.max(bh);
    }
    Ok(moves)
}

cmd!(PCB_ARRANGE_SHEET, "pcb.arrange.by_sheet", "Arrange By Sheet", "Tools > Component Placement > Arrange Within Room, one room per schematic sheet: group the board's parts by the sheet they are drawn on. Each sheet gets a room named after it (or after the component class that already holds exactly its parts, as a board from Altium has), and a sheet used several times gets one for each channel, such as `Amp.2` (an existing room of that name is reused and its bounding box filled; otherwise a new room is made, sized to fit and laid in a row to the right of the board and any rooms already there, 5 mm apart and 5 mm clear of the rightmost one). The parts are packed into their room, largest first, `gap` apart (default 2mm), and the component class of the room's name is set to the sheet's parts, so pcb.drc checks they stay inside (refused, with the fix, when a class of that name made by hand holds other parts). Locked parts stay put (and are reported by pcb.drc when that leaves them outside their room). Refuses when parts do not fit an existing room. Parts not on any sheet are left alone.", edits: true,
    example: json!({"board": 0, "gap": "2mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, gap: Option<Len> }
        let a: A = params("pcb.arrange.by_sheet", v)?;
        if a.gap.is_some_and(|g| g.0 < 0) {
            return Err(Error::Refused("gap cannot be negative: give a length such as \"2mm\", or leave it out".into()));
        }
        let gap = a.gap.map_or(2_000_000, |g| g.0);
        if s.project.boards.get(a.board).is_none() {
            return Err(Error::Refused(format!("no board {}", a.board)));
        }
        // Sheet of each designator (the first sheet it is drawn on), in sheet order.
        let mut groups: Vec<(String, Vec<Sel>, Vec<Sel>)> = vec![];
        let mut seen: Vec<String> = vec![];
        let design = coppercraft_connect::channels::expand(&s.project); // without masked parts
        for (sheet, inst) in design.project.sheets.iter().zip(&design.instances) {
            let (mut free, mut locked) = (vec![], vec![]);
            for item in &sheet.items {
                let sch::Kind::Component(c) = &item.kind else { continue };
                if seen.contains(&c.designator) { continue }
                seen.push(c.designator.clone());
                if let Some(bc) = s.project.boards[a.board].components.iter().find(|bc| bc.designator == c.designator) {
                    let sel = Sel::Board { board: a.board, id: bc.id.0 };
                    if bc.locked { locked.push(sel) } else { free.push(sel) }
                }
            }
            if !free.is_empty() {
                groups.push((super::classes::room_name(&s.project.boards[a.board], format!("{}{}", sheet.name, inst.suffix), &free, &locked), free, locked));
            }
        }
        drop(design);
        if groups.is_empty() {
            return Err(Error::Refused("no board parts belong to a schematic sheet; run pcb.update_from_schematic first".into()));
        }
        let b = &s.project.boards[a.board];
        let board_box = coppercraft_model::panel::outline_box(b);
        // Where new rooms start: right of the board and of every room already there.
        let mut next_x = rooms::rooms(b).iter().flat_map(|r| r.1.iter().map(|p| p.x)).chain([board_box.max.x]).max().unwrap_or(0) + 5_000_000;
        let top = board_box.max.y;
        let mut plans: Vec<(String, Rect, bool, Vec<(Sel, Point)>)> = vec![];
        for (name, sels, _) in &groups {
            let mut boxes: Vec<(Sel, Rect)> = sels.iter().filter_map(|sel| extent(s, *sel).map(|r| (*sel, r))).collect();
            boxes.sort_by_key(|(_, r)| -((r.max.y - r.min.y) * 1_000_000 + (r.max.x - r.min.x)));
            if let Some(room) = rooms::rooms(&s.project.boards[a.board]).into_iter().find(|r| &r.0 == name) {
                let r: Rect = room.1.into_iter().collect();
                let moves = pack_rows(&boxes, r.min.x, r.min.y, r.max.x - r.min.x, r.max.y - r.min.y, gap)
                    .map_err(|_| Error::Refused(format!("the parts of sheet {name} do not fit in room {name}; make the room bigger or the gap smaller")))?;
                plans.push((name.clone(), r, false, moves));
                continue;
            }
            let area: i64 = boxes.iter().map(|(_, r)| (r.max.x - r.min.x + gap) / 1000 * ((r.max.y - r.min.y + gap) / 1000)).sum::<i64>() * 1000 * 1000;
            let widest = boxes.iter().map(|(_, r)| r.max.x - r.min.x).max().unwrap_or(0);
            let mut w = ((area as f64 * 1.4).sqrt() as i64).max(widest + 2 * gap);
            let mut placed = None;
            for _ in 0..40 {
                // Height is a generous guess for the area plus one tall part.
                let h = (area as f64 * 1.4 / w as f64) as i64 + boxes.iter().map(|(_, r)| r.max.y - r.min.y).max().unwrap_or(0) + 2 * gap;
                if let Ok(m) = pack_rows(&boxes, next_x, top - h, w, h, gap) {
                    placed = Some((w, h, m));
                    break;
                }
                w = w * 5 / 4;
            }
            let (w, h, moves) = placed.ok_or_else(|| Error::Refused(format!("could not lay out sheet {name}")))?;
            plans.push((name.clone(), Rect::new(pt(next_x, top - h), pt(next_x + w, top)), true, moves));
            next_x += w + 5_000_000;
        }
        let (mut moved, mut made, mut placed_ids) = (0, vec![], Vec::<u64>::new());
        let classes = super::classes::hold_sheets(board_mut(s, a.board)?, &groups)?;
        for (name, rect, new_room, moves) in plans {
            for (sel, d) in &moves {
                transform(s, *sel, &|p| p + *d, 0.0)?;
                if let Sel::Board { id, .. } = sel { placed_ids.push(*id) }
            }
            moved += moves.len();
            if new_room {
                rooms::add(board_mut(s, a.board)?, &name, false, &coppercraft_model::geom::Polygon::rect(rect).outline).map_err(Error::Refused)?;
                made.push(name);
            }
        }
        // Parts left where they were: locked, or not drawn on any sheet.
        let left: Vec<String> = s.project.boards[a.board].components.iter().filter(|c| !placed_ids.contains(&c.id.0)).map(|c| c.designator.clone()).collect();
        let mut message = format!("Arranged {moved} part(s) into {} room(s), one per sheet", groups.len());
        if !made.is_empty() {
            message += &format!(" ({} new)", made.len());
        }
        if left.is_empty() {
            message += "; every part was placed";
        } else {
            let shown: Vec<&str> = left.iter().take(6).map(String::as_str).collect();
            message += &format!("; {} part(s) left where they were (locked, or not on any sheet): {}{}", left.len(), shown.join(", "), if left.len() > 6 { ", ..." } else { "" });
        }
        Ok(json!({"moved": moved, "rooms_made": made, "classes_set": classes, "sheets": groups.len(), "left": left, "message": message}))
    });

cmd!(PCB_ARRANGE_RECTANGLE, "pcb.arrange.within_rectangle", "Arrange Within Rectangle", "Tools > Component Placement > Arrange Within Rectangle: pack parts (`designators`, or the selection) into rows inside a rectangle (`x`, `y` is the bottom left corner, `width`, `height`), largest first, with `gap` between them (default 2mm, room for the designators). With no rectangle, the area the parts cover now is used. Locked parts stay put and are skipped. Refuses when the parts do not fit.", edits: true,
    example: json!({"designators": ["R1", "R2", "C1"], "x": "10mm", "y": "10mm", "width": "30mm", "height": "20mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, designators: Option<Vec<String>>, x: Option<crate::commands::Len>, y: Option<crate::commands::Len>, width: Option<crate::commands::Len>, height: Option<crate::commands::Len>, gap: Option<crate::commands::Len> }
        let a: A = params("pcb.arrange.within_rectangle", v)?;
        if a.gap.is_some_and(|g| g.0 < 0) {
            return Err(Error::Refused("gap cannot be negative: give a length such as \"2mm\", or leave it out".into()));
        }
        for (name, size) in [("width", a.width), ("height", a.height)] {
            if size.is_some_and(|l| l.0 <= 0) {
                return Err(Error::Refused(format!("{name} must be more than 0 when given (for example \"30mm\")")));
            }
        }
        let sels = parts(s, a.board, &a.designators)?;
        let gap = a.gap.map_or(2_000_000, |g| g.0);
        let mut boxes: Vec<(Sel, Rect)> = vec![];
        let mut skipped = vec![];
        for sel in sels {
            let Sel::Board { id, .. } = sel else { continue };
            let c = s.project.boards[a.board].components.iter().find(|c| c.id.0 == id).unwrap();
            if c.locked {
                skipped.push(c.designator.clone());
            } else if let Some(r) = extent(s, sel) {
                boxes.push((sel, r));
            }
        }
        if boxes.is_empty() {
            return Err(Error::Refused("every part is locked; unlock some (pcb.unlock) first".into()));
        }
        let cover = boxes.iter().fold(Rect::EMPTY, |acc, (_, r)| acc.union(*r));
        let (x0, y0) = (a.x.map_or(cover.min.x, |l| l.0), a.y.map_or(cover.min.y, |l| l.0));
        let (w, h) = (a.width.map_or(cover.max.x - cover.min.x, |l| l.0), a.height.map_or(cover.max.y - cover.min.y, |l| l.0));
        boxes.sort_by_key(|(_, r)| -((r.max.y - r.min.y) * 1_000_000 + (r.max.x - r.min.x)));
        let moves = pack_rows(&boxes, x0, y0, w, h, gap)?;
        for (sel, d) in &moves {
            transform(s, *sel, &|p| p + *d, 0.0)?;
        }
        Ok(json!({"moved": moves.len(), "skipped_locked": skipped}))
    });
