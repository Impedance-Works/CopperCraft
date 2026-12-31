//! Finding a published stackup and putting it on a board: `pcb.stackup.presets`,
//! `pcb.stackup.preview` and `pcb.stackup.apply`. The Layer Stack Manager's picker shows the same
//! [`Plan`] the commands return.

use super::board_mut;
use super::stack_moves::{Moves, by_count, carry, copper_rows, follow};
use super::stackup::describe;
use crate::stackups::{self as cat, Filter, Row, Stackup};
use crate::{Command, Error, Result, params};
use coppercraft_model::geom::{Coord, to_mm};
use coppercraft_model::impedance::{self as imp, ImpedanceProfile};
use coppercraft_model::pcb::{self, ChosenStackup, Kind, Layer, LayerStack, StackKind};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_STACKUP_PRESETS, &PCB_STACKUP_PREVIEW, &PCB_STACKUP_APPLY]
}

pub(super) fn is_cu(l: &pcb::StackLayer) -> bool {
    matches!(l.kind, StackKind::Signal | StackKind::Plane)
}

fn and(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// An object on a layer a smaller stack drops.
#[derive(Debug, Clone, PartialEq)]
pub struct Blocker {
    pub id: u64,
    /// `Polygon 1`, `track`, `U3`.
    pub name: String,
    /// The dropped layer's name.
    pub layer: String,
    pub shelved: bool,
    /// A polygon pour.
    pub pour: bool,
}

/// What is on the copper layers of `b` that `moves` drops, by layer from the top.
pub(super) fn in_the_way(b: &pcb::Board, moves: &Moves) -> Vec<Blocker> {
    let mut out = vec![];
    for (p, row) in copper_rows(&b.stack).into_iter().enumerate().filter(|(p, _)| moves.drops(*p)) {
        let mut add = |id: u64, what: String, shelved: bool, pour: bool| out.push(Blocker { id, name: what, layer: row.name.clone(), shelved, pour });
        let on = |it: &pcb::Item, mirror: bool| it.kind.layers().into_iter().flatten().any(|l| moves.place(l, mirror) == Some(p));
        for (it, shelved) in b.items.iter().map(|i| (i, false)).chain(b.shelved.iter().map(|i| (i, true))) {
            if on(it, false) {
                let what = match &it.kind {
                    Kind::Pour(p) => p.name.as_str(),
                    Kind::Track { .. } => "track",
                    Kind::Arc { .. } => "arc",
                    Kind::Via(_) => "via",
                    Kind::Pad(_) => "pad",
                    Kind::Fill { .. } => "fill",
                    Kind::Region { .. } => "region",
                    Kind::Text(_) => "text",
                    Kind::Dimension(_) => "dimension",
                };
                add(it.id.0, what.into(), shelved, matches!(it.kind, Kind::Pour(_)));
            }
        }
        for c in b.components.iter().filter(|c| c.footprint.items.iter().any(|i| on(i, c.bottom()))) {
            add(c.id.0, c.designator.clone(), false, false);
        }
    }
    out
}

/// What each copper layer of `b` from place `first` down has of `blocked`, in words, with its place.
fn by_layer(b: &pcb::Board, first: usize, blocked: &[Blocker]) -> Vec<(usize, String)> {
    let cu = copper_rows(&b.stack);
    let mut out = vec![];
    for (i, row) in cu.iter().enumerate().take(cu.len().saturating_sub(1)).skip(first) {
        let mut names: Vec<(String, usize)> = vec![];
        for x in blocked.iter().filter(|x| x.layer == row.name) {
            match names.iter_mut().find(|n| n.0 == x.name) {
                Some(n) => n.1 += 1,
                None => names.push((x.name.clone(), 1)),
            }
        }
        if names.is_empty() {
            continue;
        }
        let more = names.len().saturating_sub(4);
        let mut parts: Vec<String> = names.into_iter().take(4).map(|(n, k)| if k > 1 { format!("{k} {n}s") } else if n.starts_with(|c: char| c.is_lowercase()) { format!("1 {n}") } else { n }).collect();
        if more > 0 {
            parts.push(format!("{more} more"));
        }
        out.push((i, format!("{} has {}", row.name, and(&parts))));
    }
    out
}

/// What to delete or move (`this polygon`, `it`), and a last sentence when some of it is shelved.
fn nouns(blocked: &[Blocker]) -> (&'static str, &'static str, &'static str) {
    let ids: std::collections::HashSet<u64> = blocked.iter().map(|x| x.id).collect();
    let noun = match (blocked.iter().all(|x| x.pour), ids.len()) {
        (true, 1) => "this polygon",
        (true, _) => "these polygons",
        (_, 1) => "this object",
        _ => "these objects",
    };
    let shelved = if blocked.iter().any(|x| x.shelved) { " Unshelve the shelved pours to reach them." } else { "" };
    (noun, if ids.len() == 1 { "it" } else { "them" }, shelved)
}

/// Why `blocked` stops new layers that leave out the ones it is on, and what to do about it.
pub(super) fn left_out(b: &pcb::Board, blocked: &[Blocker]) -> (String, String) {
    let has = by_layer(b, 1, blocked);
    let cu = copper_rows(&b.stack);
    let names: Vec<String> = has.iter().map(|(i, _)| cu[*i].name.clone()).collect();
    let (noun, them, shelved) = nouns(blocked);
    let out = if has.len() == 1 { "it" } else { "them" };
    (format!("{}, and the new layers leave {out} out.", and(&has.into_iter().map(|h| h.1).collect::<Vec<_>>())), format!("Name {} in `layers`, or delete {noun} or move {them} to another layer first.{shelved}", and(&names)))
}

/// Why `blocked` stops a stack of `m` layers, and what to do about it.
pub(super) fn refusal(b: &pcb::Board, m: usize, blocked: &[Blocker]) -> (String, String) {
    let (deep, has): (Vec<usize>, Vec<String>) = by_layer(b, m.saturating_sub(1), blocked).into_iter().unzip();
    let deepest = deep.last().map_or(m, |i| i + 2 + i % 2);
    let (noun, them, shelved) = nouns(blocked);
    let cu = copper_rows(&b.stack);
    let none = match has.len() {
        1 => "does not have that layer",
        2 => "has neither layer",
        _ => "has none of these layers",
    };
    let (top, bottom) = (cu.first().map_or("the top", |l| l.name.as_str()), cu.last().map_or("the bottom layer", |l| l.name.as_str()));
    (format!("{}, and a {m}-layer board {none}.", and(&has)), format!("Delete {noun} or move {them} to {top} or {bottom} first, or choose a stackup with {deepest} or more layers.{shelved}"))
}

/// What a line of [`Plan::changes`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Kept,
    Added,
    Removed,
    Changed,
    Warning,
}

/// A profile's track width on the first layer it routes on, before and after.
#[derive(Debug, Clone, PartialEq)]
pub struct Rewidth {
    pub profile: String,
    pub layer: String,
    pub before: Option<Coord>,
    pub after: Option<Coord>,
}

/// What putting a stackup on a board does, worked out without changing the board.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The board's stack afterwards. Drawn even when `blocked` stops it.
    pub stack: LayerStack,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Inner layers that stay.
    pub kept: Vec<String>,
    pub widths: Vec<Rewidth>,
    /// Objects on layers the stackup does not have: nothing can change until they are gone.
    pub blocked: Vec<Blocker>,
    /// The same in sentences, for a person.
    pub changes: Vec<(Change, String)>,
}

/// `b`'s stack with the copper weights and dielectrics of `s`, its layer names, planes and mask
/// kept.
fn fit(b: &pcb::Board, s: &Stackup) -> LayerStack {
    let m = s.copper();
    let old = copper_rows(&b.stack);
    let from = by_count(old.len().max(2), m);
    let names = super::stackup::counted(b, m);
    let mut stack = s.stack(|i| names[i].clone());
    for (i, l) in stack.layers.iter_mut().filter(|l| is_cu(l)).enumerate() {
        // An imported plane layer stays the layer its copper is on.
        if let Some(p @ Layer::Plane(_)) = from[i].and_then(|p| old.get(p)?.layer) {
            l.layer = Some(p);
        }
    }
    let first = b.stack.layers.iter().position(is_cu).unwrap_or(b.stack.layers.len());
    let last = b.stack.layers.iter().rposition(is_cu).map_or(b.stack.layers.len(), |i| i + 1);
    let mut layers = b.stack.layers[..first].to_vec();
    layers.append(&mut stack.layers);
    layers.extend_from_slice(&b.stack.layers[last..]);
    for l in layers.iter_mut().filter(|l| l.kind == StackKind::SolderMask) {
        l.dielectric_constant = s.mask_dk.or(l.dielectric_constant);
        l.thickness = s.mask.unwrap_or(l.thickness);
    }
    LayerStack { layers }
}

/// The widths `profiles` get on the first layer of `stack` they solve on.
fn width(stack: &LayerStack, p: &ImpedanceProfile) -> Option<(String, Coord)> {
    imp::solve(stack, p).into_iter().find_map(|r| r.ok()).map(|r| (r.name, r.width))
}

/// Work out what putting `s` on `b` changes.
pub fn plan(b: &pcb::Board, s: &Stackup) -> Plan {
    let stack = fit(b, s);
    let names = |st: &LayerStack| st.layers.iter().filter(|l| is_cu(l)).map(|l| l.name.clone()).collect::<Vec<_>>();
    let (old, new) = (names(&b.stack), names(&stack));
    let inner = |v: &[String]| v.get(1..v.len().saturating_sub(1)).unwrap_or(&[]).to_vec();
    let (added, removed): (Vec<_>, Vec<_>) = (inner(&new).into_iter().filter(|n| !old.contains(n)).collect(), inner(&old).into_iter().filter(|n| !new.contains(n)).collect());
    let kept: Vec<String> = inner(&old).into_iter().filter(|n| new.contains(n)).collect();
    let moves = Moves::onto(b, &stack);
    let blocked = in_the_way(b, &moves);
    let after = follow(b, &moves);
    let widths = b.impedance.iter().zip(&after).filter_map(|(p, q)| {
        let (was, now) = (width(&b.stack, p), width(&stack, q));
        let layer = now.as_ref().or(was.as_ref())?.0.clone();
        Some(Rewidth { profile: p.name.clone(), layer, before: was.map(|w| w.1), after: now.map(|w| w.1) })
    }).collect();
    let mut plan = Plan { stack, added, removed, kept, widths, blocked, changes: vec![] };
    plan.changes = if plan.blocked.is_empty() { sentences(b, &plan, old.len()) } else { blocked_sentences(b, &plan, s.copper()) };
    plan
}

fn blocked_sentences(b: &pcb::Board, p: &Plan, m: usize) -> Vec<(Change, String)> {
    let (why, fix) = refusal(b, m, &p.blocked);
    vec![(Change::Removed, why), (Change::Warning, fix)]
}

fn sentences(b: &pcb::Board, p: &Plan, was: usize) -> Vec<(Change, String)> {
    let mut out = vec![];
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let inner_pours = b.items.iter().chain(&b.shelved).any(|i| matches!(&i.kind, Kind::Pour(q) if p.kept.iter().any(|k| b.stack.layers.iter().any(|l| l.name == *k && l.layer == Some(q.layer)))));
    let keep = match (p.kept.len(), inner_pours) {
        (0, _) => String::new(),
        (n, true) => format!(" {} keep{} {} names, type and polygons.", and(&p.kept), if n == 1 { "s" } else { "" }, if n == 1 { "its" } else { "their" }),
        (n, false) => format!(" {} keep{} {} name{} and type.", and(&p.kept), if n == 1 { "s" } else { "" }, if n == 1 { "its" } else { "their" }, s(n)),
    };
    let cu: Vec<&pcb::StackLayer> = p.stack.layers.iter().filter(|l| is_cu(l)).collect();
    if let Some(first) = p.added.first() {
        let above = cu.iter().position(|l| l.name == *first).and_then(|i| cu.get(i.checked_sub(1)?)).map_or("", |l| l.name.as_str());
        let n = p.added.len();
        out.push((Change::Added, format!("{n} copper layer{} added below {above}: {}.{keep}", s(n), and(&p.added))));
    } else if !p.removed.is_empty() {
        out.push((Change::Removed, format!("{} {} removed. Nothing is on {}.{keep}", and(&p.removed), if p.removed.len() == 1 { "is" } else { "are" }, if p.removed.len() == 1 { "it" } else { "them" })));
    } else {
        out.push((Change::Kept, format!("Same {was} copper layers.{keep}")));
    }
    let moved = p.widths.iter().any(|w| w.before != w.after);
    if !p.widths.is_empty() {
        let n = p.widths.len();
        let mm = |w: Option<Coord>| w.map_or("no width".into(), |w| format!("{:.3}", to_mm(w)));
        let each: Vec<String> = p.widths.iter().map(|w| if w.before == w.after { format!("{} stays {}", w.profile, mm(w.after)) } else { format!("{} {} to {}", w.profile, mm(w.before), mm(w.after)) }).collect();
        // Say which layer the widths are for when the board routes on others too.
        let others = cu.len() > 2 && cu[1..cu.len() - 1].iter().any(|l| l.kind == StackKind::Signal);
        let on = if others { format!(" on {}", p.widths[0].layer) } else { String::new() };
        out.push((Change::Changed, format!("{n} impedance profile{} recalculated: {} mm{on}.", s(n), each.join(", "))));
    }
    // A new signal layer next to an outer one leaves the outer tracks without a plane.
    let bare: Vec<(&str, &str)> = [(1, 0), (cu.len().wrapping_sub(2), cu.len() - 1)].into_iter().filter_map(|(i, o)| cu.get(i).filter(|l| cu.len() > 2 && l.kind == StackKind::Signal && p.added.contains(&l.name)).map(|l| (l.name.as_str(), cu[o].name.as_str()))).collect();
    if !bare.is_empty() {
        let (a, o): (Vec<String>, Vec<String>) = bare.iter().map(|(a, o)| (a.to_string(), o.to_string())).unzip();
        out.push((Change::Warning, format!("Set {} to Plane, so tracks on {} have a plane next to them.", and(&a), and(&o))));
    } else if moved && b.items.iter().any(|i| matches!(i.kind, Kind::Track { .. })) {
        out.push((Change::Warning, "Tracks already routed keep their width. Run DRC to find the ones that no longer fit.".into()));
    }
    out
}

/// Put stackup `s` on the board: its copper weights, dielectrics and mask Dk. Layers that stay
/// keep their names and kinds, copper on the old bottom moves to the new one, and the board
/// remembers which stackup it is.
pub(super) fn apply(b: &mut pcb::Board, s: &Stackup) -> Result<Plan> {
    let p = plan(b, s);
    carry(b, &Moves::onto(b, &p.stack), |b, blocked| refusal(b, s.copper(), blocked))?;
    let old = std::mem::replace(&mut b.stack, p.stack.clone());
    b.stack.keep_altium(&old);
    b.stackup = Some(ChosenStackup { id: s.id.into(), name: s.name.into(), fab: s.fab.unwrap_or("").into(), source: s.source.into(), read: if s.source.is_empty() { String::new() } else { cat::catalogue().read.into() }, assumed: s.assumed(), changed: false });
    Ok(p)
}

/// The stackup called `name`, or a refusal with the ones it could be.
pub(super) fn find(name: &str) -> Result<&'static Stackup> {
    cat::find(name).map_err(|hits| {
        let list: Vec<&str> = if hits.is_empty() { vec!["JLC04161H-7628", "Everyday 4-layer", "4-layer for USB and Ethernet"] } else { hits.iter().take(8).map(|s| if hits.iter().filter(|x| x.name == s.name).count() > 1 { s.id } else { s.name }).collect() };
        let (what, some) = if hits.is_empty() { ("no", "such as") } else { ("more than one", "one of") };
        Error::Refused(format!("{what} stackup preset `{name}`: use {some} {}{} (pcb.stackup.presets lists and searches them)", list.join(", "), if hits.len() > 8 { "..." } else { "" }))
    })
}

fn round3(v: Coord) -> f64 {
    (to_mm(v) * 1000.0).round() / 1000.0
}

fn stackup_json(s: &Stackup) -> Value {
    let named = s.stack(|i| (format!("L{}", i + 1), StackKind::Signal));
    let rows: Vec<Value> = s.rows.iter().zip(&named.layers).map(|(r, l)| match r {
        Row::Copper { thickness, oz } => json!({"kind": "copper", "thickness_mm": to_mm(*thickness), "copper": format!("{oz}oz")}),
        Row::Dielectric { thickness, dk, assumed, .. } => json!({"kind": "dielectric", "name": l.name, "material": l.material, "thickness_mm": to_mm(*thickness), "dk": dk, "dk_assumed": assumed}),
    }).collect();
    let mut v = json!({"id": s.id, "name": s.name, "fab": s.fab.unwrap_or("any"), "status": s.status.text(), "copper_layers": s.copper(), "outer_copper": format!("{}oz", s.outer_oz()), "nominal_mm": round3(s.nominal), "thickness_mm": round3(s.thickness()),
        "dk_assumed": !s.assumed().is_empty(), "width_50ohm_mm": s.widths(0)[0].map(round3), "source": s.source, "read": if s.source.is_empty() { "" } else { cat::catalogue().read }, "mask_dk": s.mask_dk, "rows": rows});
    let made: Vec<&str> = s.made_by.iter().map(|m| m.0).collect();
    for (k, x) in [("note", s.note), ("purpose", s.purpose), ("impedance", s.impedance)] {
        if !x.is_empty() {
            v[k] = json!(x);
        }
    }
    if !made.is_empty() {
        v["made_by"] = json!(made);
    }
    v
}

cmd!(PCB_STACKUP_PRESETS, "pcb.stackup.presets", "Stackup Presets", "List stackups for pcb.stackup.apply: what fabs publish, ply by ply, and portable ones close to what several fabs build. Narrow the list with `fab` (\"JLCPCB\", \"PCBWay\"..., or \"any\" for the portable ones, which it lists when no filter is given), `layers` (copper layers, 2 or more), `thickness` (\"1.6mm\", more than zero), `outer_copper` (\"1oz\", more than zero) and `search` (words from the name, purpose or glass style); at most `limit` (20) come back, a fab's default first, and `total` says how many match. Each has its plies with thickness, material and Dk (`dk_assumed` where the fab gives none and it is our estimate), the 50 ohm outer track width, the page it was read from and the day, and its `status` (Fab default, Standard, Ask the fab, Extra cost). Fabs change their stackups: check the source before ordering controlled impedance, and use the fab's own stackup for it, not a portable one.", edits: false, effect: Reads,
    example: json!({"fab": "JLCPCB", "layers": 4}),
    run: |_s, v| {
        #[derive(Deserialize)]
        struct A { fab: Option<String>, layers: Option<usize>, thickness: Option<super::Len>, outer_copper: Option<Value>, #[serde(default)] search: String, limit: Option<usize> }
        let a: A = params("pcb.stackup.presets", v)?;
        let c = cat::catalogue();
        let nothing = a.fab.is_none() && a.layers.is_none() && a.thickness.is_none() && a.outer_copper.is_none() && a.search.trim().is_empty();
        let fab = match a.fab.as_deref().map(str::trim) {
            None if nothing => Some("any".to_string()),
            None => None,
            Some(f) => {
                let k = cat::key(f);
                let hit = if matches!(k.as_str(), "any" | "anyfab" | "portable") { Some("any") } else { c.fabs.iter().find(|x| !k.is_empty() && cat::key(x.name).starts_with(&k)).map(|x| x.name) };
                Some(hit.ok_or_else(|| Error::Refused(format!("no stackups from `{f}`: use \"any\" for portable ones, or one of {}", c.fabs.iter().map(|x| x.name).collect::<Vec<_>>().join(", "))))?.to_string())
            }
        };
        if let Some(t) = a.thickness && t.0 <= 0 {
            return Err(Error::Refused("thickness must be more than zero: write it like \"1.6mm\"".into()));
        }
        if a.layers == Some(0) {
            return Err(Error::Refused("layers: a stackup has 2 or more copper layers".into()));
        }
        let outer = a.outer_copper.as_ref().map(super::stackup::copper).transpose()?.map(|t| (t as f64 / 17_500.0).round() / 2.0);
        let filter = Filter { fab, layers: a.layers.map(|n| (n, n)), thickness: a.thickness.map(|t| t.0), outer, search: a.search };
        let list = filter.list();
        let fabs: Vec<Value> = c.fabs.iter().map(|f| json!({"fab": f.name, "stackups": c.stackups.iter().filter(|s| s.fab == Some(f.name)).count(), "note": f.note})).collect();
        let mut out = json!({"total": list.len(), "presets": list.iter().take(a.limit.unwrap_or(20)).map(|s| stackup_json(s)).collect::<Vec<_>>(), "read": c.read, "fabs": fabs});
        if list.is_empty() {
            out["hint"] = json!("nothing matches: leave out a filter, or search with fewer words");
        }
        Ok(out)
    });

/// A plan as the commands return it.
fn plan_json(b: &pcb::Board, s: &Stackup, p: &Plan) -> Value {
    let diel: Vec<&str> = p.stack.layers.iter().filter(|l| l.kind == StackKind::Dielectric).map(|l| l.name.as_str()).collect();
    let mut v = json!({"id": s.id, "stackup": s.name, "fab": s.fab.unwrap_or("any"), "status": s.status.text(), "copper_layers": {"before": b.stack.copper_count(), "after": s.copper()}, "thickness_mm": {"before": round3(b.thickness()), "after": round3(p.stack.thickness())},
        "layers_added": p.added, "layers_kept": p.kept, "layers_removed": p.removed,
        "impedance": p.widths.iter().map(|w| json!({"profile": w.profile, "layer": w.layer, "before_mm": w.before.map(round3), "after_mm": w.after.map(round3)})).collect::<Vec<_>>(),
        "changes": p.changes.iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), "dk_assumed": s.assumed().iter().filter_map(|i| diel.get(*i)).collect::<Vec<_>>(), "source": s.source});
    if !p.blocked.is_empty() {
        v["blocked"] = json!(p.blocked.iter().map(|x| json!({"id": x.id, "name": x.name, "layer": x.layer})).collect::<Vec<_>>());
    }
    v
}

#[derive(Deserialize)]
struct Pick {
    #[serde(default)]
    board: usize,
    stackup: String,
}

cmd!(PCB_STACKUP_PREVIEW, "pcb.stackup.preview", "Preview Stackup", "What pcb.stackup.apply would do to the board, without doing it: the copper layers added, kept and removed, every impedance profile's track width before and after, the finished thickness, and `changes`, the same in sentences. `blocked` lists the objects on layers the stackup does not have; pcb.stackup.apply refuses until they are deleted or moved.", edits: false, effect: Reads,
    example: json!({"board": 0, "stackup": "Everyday 4-layer"}),
    run: |s, v| {
        let a: Pick = params("pcb.stackup.preview", v)?;
        let x = find(&a.stackup)?;
        let b = s.project.boards.get(a.board).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        Ok(plan_json(b, x, &plan(b, x)))
    });

cmd!(PCB_STACKUP_APPLY, "pcb.stackup.apply", "Use Stackup", "Put a stackup from pcb.stackup.presets on the board, by `stackup`, its name or id (\"JLC04161H-7628\", \"Everyday 4-layer\"): the copper layer count and weights, and every dielectric's thickness, material and Dk. Layers that stay keep their names, type and polygons; new ones are signal layers above the bottom; copper on the old bottom layer moves to the new one. Impedance profiles are worked out again, but tracks keep their width. Returns what changed, as pcb.stackup.preview. The board remembers the stackup, and which Dk values are assumed. Fewer layers are refused while objects are on the ones that would go.", edits: true,
    example: json!({"board": 0, "stackup": "JLC04161H-7628"}),
    run: |s, v| {
        let a: Pick = params("pcb.stackup.apply", v)?;
        let x = find(&a.stackup)?;
        let b = board_mut(s, a.board)?;
        let was = plan_json(b, x, &plan(b, x));
        apply(b, x)?;
        let mut out = was;
        out["layers"] = describe(b)["layers"].take();
        out["message"] = json!(format!("Stackup {}: {}", x.title(), out["changes"][0].as_str().unwrap_or("")));
        Ok(out)
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::{Value, json};

    /// A 4-layer board with a GND pour on L2 and a PWR pour on L3, and two impedance profiles.
    fn four() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": ["Top Layer", {"name": "GND", "kind": "plane"}, {"name": "PWR", "kind": "plane"}, "Bottom Layer"]})).unwrap();
        for (net, layer) in [("GND", 1), ("VCC", 2)] {
            s.run("pcb.pour.add", json!({"net": net, "layer": layer, "points": [[0, 0], ["10mm", 0], ["10mm", "10mm"]], "settings": {"remove_islands": false}})).unwrap();
        }
        s.run("pcb.place.line", json!({"board": 0, "layer": 3, "width": "0.2mm", "points": [["1mm", "1mm"], ["5mm", "1mm"]]})).unwrap();
        s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
        s.run("pcb.impedance.profile", json!({"board": 0, "name": "90R USB", "target": 90, "differential": true})).unwrap();
        s
    }

    fn texts(v: &Value) -> Vec<&str> {
        v["changes"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect()
    }

    #[test]
    fn a_preview_says_what_applying_then_does_and_changes_nothing() {
        let mut s = four();
        let before = s.project.clone();
        for name in ["4-layer for USB and Ethernet", "JLC06161H-2116", "Generic 4-layer 1.6mm"] {
            s.project = before.clone();
            let said = s.run("pcb.stackup.preview", json!({"board": 0, "stackup": name})).unwrap();
            assert_eq!(s.project, before);
            let steps = s.edits;
            let did = s.run("pcb.stackup.apply", json!({"board": 0, "stackup": name})).unwrap();
            assert_eq!(s.edits, steps + 1, "one undo step");
            for k in ["changes", "layers_added", "layers_kept", "impedance", "thickness_mm", "copper_layers", "dk_assumed"] {
                assert_eq!(said[k], did[k], "{name} {k}");
            }
            // The widths it promised are the ones the board now solves to.
            let now = s.run("pcb.impedance", json!({"board": 0})).unwrap();
            for (p, w) in now["profiles"].as_array().unwrap().iter().zip(did["impedance"].as_array().unwrap()) {
                let nm = p["layers"][0]["width"].as_f64().unwrap();
                assert!((nm / 1e6 - w["after_mm"].as_f64().unwrap()).abs() < 0.0006, "{p} {w}");
            }
            assert!((s.project.boards[0].thickness() as f64 / 1e6 - did["thickness_mm"]["after"].as_f64().unwrap()).abs() < 0.0006);
            s.run("edit.undo", json!({})).unwrap();
            assert_eq!(s.project, before);
        }
    }

    #[test]
    fn changes_are_told_in_sentences() {
        let mut s = four();
        let v = s.run("pcb.stackup.preview", json!({"board": 0, "stackup": "portable-4l-1.6-thin"})).unwrap();
        let t = texts(&v);
        assert_eq!(t[0], "Same 4 copper layers. GND and PWR keep their names, type and polygons.");
        assert!(t[1].starts_with("2 impedance profiles recalculated: 50R 0.3") && t[1].ends_with(" to 0.192 mm."), "{t:?}");
        assert_eq!(t[2], "Tracks already routed keep their width. Run DRC to find the ones that no longer fit.");
        assert_eq!(v["dk_assumed"], json!(["Prepreg 1", "Core 1", "Prepreg 2"]));
        let v = s.run("pcb.stackup.preview", json!({"board": 0, "stackup": "JLC06161H-2116"})).unwrap();
        let t = texts(&v);
        assert_eq!(t[0], "2 copper layers added below PWR: Mid-Layer 3 and Mid-Layer 4. GND and PWR keep their names, type and polygons.");
        assert!(t[1].ends_with(" mm on Top Layer."), "{t:?}");
        assert_eq!(t[2], "Set Mid-Layer 4 to Plane, so tracks on Bottom Layer have a plane next to them.");
        assert_eq!(v["dk_assumed"], json!(["Prepreg 1b", "Prepreg 3a"]));
    }

    #[test]
    fn fewer_layers_are_refused_with_the_objects_in_the_way() {
        let mut s = four();
        let v = s.run("pcb.stackup.preview", json!({"board": 0, "stackup": "Simple 2-layer"})).unwrap();
        assert_eq!(texts(&v), ["GND has Polygon 1 and PWR has Polygon 2, and a 2-layer board has neither layer.", "Delete these polygons or move them to Top Layer or Bottom Layer first, or choose a stackup with 4 or more layers."]);
        let ids = [0, 1].map(|i| v["blocked"][i]["id"].as_u64().unwrap());
        let sel = |id: u64| json!({"in": "board", "board": 0, "id": id});
        let before = s.project.clone();
        let e = s.run("pcb.stackup.apply", json!({"board": 0, "stackup": "Simple 2-layer"})).unwrap_err().to_string();
        assert!(e.contains("GND has Polygon 1 and PWR has Polygon 2") && e.contains("4 or more layers"), "{e}");
        assert_eq!(s.project, before);
        s.run("pcb.stackup.layer", json!({"board": 0, "layer": "GND", "kind": "signal"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 1, "width": "0.2mm", "points": [["12mm", "1mm"], ["15mm", "1mm"], ["15mm", "5mm"]]})).unwrap();
        s.run("edit.delete", json!({"items": ids.map(sel)})).unwrap();
        let v = s.run("pcb.stackup.preview", json!({"board": 0, "stackup": "Simple 2-layer"})).unwrap();
        assert_eq!(texts(&v)[0], "GND has 2 tracks, and a 2-layer board does not have that layer.");
        for x in v["blocked"].as_array().unwrap() {
            s.run("edit.delete", json!({"items": [sel(x["id"].as_u64().unwrap())]})).unwrap();
        }
        let v = s.run("pcb.stackup.apply", json!({"board": 0, "stackup": "Simple 2-layer"})).unwrap();
        assert_eq!(texts(&v)[0], "GND and PWR are removed. Nothing is on them.");
        assert_eq!(s.project.boards[0].stack.copper_count(), 2);
    }

    #[test]
    fn the_board_remembers_its_stackup_until_the_layers_are_built_anew() {
        let mut s = four();
        s.run("pcb.stackup.apply", json!({"board": 0, "stackup": "JLC06161H-2116"})).unwrap();
        let chosen = |s: &Session| s.project.boards[0].stackup.clone();
        let c = chosen(&s).unwrap();
        assert_eq!((c.fab.as_str(), c.assumed.as_slice(), c.changed, c.source.as_str()), ("JLCPCB", [1, 5].as_slice(), false, "https://jlcpcb.com/impedance"));
        let b = &s.project.boards[0];
        let row = b.stack.layers.iter().position(|l| l.name == "Prepreg 1b").unwrap();
        assert!(c.assumes(&b.stack, row) && !c.assumes(&b.stack, row - 1));
        // Filling in a Dk that was assumed is not a change to the fab's stackup. A thickness is.
        s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Prepreg 1b", "dk": 4.15})).unwrap();
        assert_eq!((chosen(&s).unwrap().assumed, chosen(&s).unwrap().changed), (vec![5], false));
        s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Core 1", "thickness": "0.31mm"})).unwrap();
        assert!(chosen(&s).unwrap().changed);
        s.run("pcb.stackup.apply", json!({"board": 0, "stackup": "JLC06161H-2116"})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "copper": "2oz"})).unwrap();
        assert!(chosen(&s).unwrap().changed);
        s.run("pcb.stackup", json!({"board": 0, "layers": 8})).unwrap();
        assert_eq!(chosen(&s), None);
    }

    #[test]
    fn presets_are_listed_and_filtered() {
        let mut s = crate::session();
        let list = s.run("pcb.stackup.presets", json!({})).unwrap();
        assert!(list["presets"].as_array().unwrap().iter().all(|p| p["fab"] == "any" && p["dk_assumed"] == true));
        let list = s.run("pcb.stackup.presets", json!({"fab": "pcbway", "layers": 4, "thickness": "1.6mm", "outer_copper": "1oz", "limit": 2})).unwrap();
        assert!(list["total"].as_u64().unwrap() > 2 && list["presets"].as_array().unwrap().len() == 2);
        assert!(list["presets"][0]["source"].as_str().unwrap().starts_with("https://www.pcbway.com/") && list["presets"][0]["read"] == "2026-12-24", "{list}");
        for old in ["JLC 2-layer 1.6mm", "Generic 4-layer 1.6mm"] {
            let p = &s.run("pcb.stackup.presets", json!({"search": old})).unwrap()["presets"][0];
            assert_eq!((p["name"].as_str(), p["source"].as_str(), p["status"].as_str()), (Some(old), Some(""), Some("No source")));
        }
        assert!(s.run("pcb.stackup.presets", json!({"fab": "acme"})).unwrap_err().to_string().contains("OSH Park"));
        assert!(s.run("pcb.stackup.presets", json!({"search": "zzz"})).unwrap()["hint"].is_string());
    }
    #[test]
    fn preset_filters_refuse_impossible_sizes() {
        let mut s = crate::session();
        for (params, want) in [
            (json!({"outer_copper": "-1oz"}), "copper weight"),
            (json!({"outer_copper": "0oz"}), "copper weight"),
            (json!({"thickness": "-1mm"}), "thickness"),
            (json!({"layers": 0}), "copper layers"),
        ] {
            let e = s.run("pcb.stackup.presets", params).unwrap_err().to_string();
            assert!(e.contains(want), "{e}");
        }
    }
}
