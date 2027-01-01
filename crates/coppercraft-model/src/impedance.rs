//! Controlled impedance: named profiles (Layer Stack Manager > Impedance), and the track width,
//! and for a differential pair the gap, that each needs on each signal layer, from the stack's
//! dielectric heights, Dk and copper thickness.
//!
//! The impedance is worked out from the electric field of the cross-section (`field.rs`), to
//! [`ACCURACY`]. The published closed forms used before (Hammerstad and Jensen, Wheeler, IPC-2141A
//! for pairs) were up to 11 % high for one track of thick copper near its plane, and far more for
//! a pair with a narrow gap.
//!
//! Solder mask over a surface track is off by default (bare copper). A profile with `solder_mask`
//! coats the track with the stack's mask on that side: its thickness and Dk, or 10 um and
//! [`MASK_DK`] when the stack does not say.

use crate::field::Section;
use crate::pcb::{DEFAULT_MASK, Layer, LayerStack, StackKind, StackLayer};
use crate::rules::Rule;
use coppercraft_geom::Coord;
use serde::{Deserialize, Serialize};

/// A differential pair's gap when the profile gives neither a gap nor a ratio: 0.15 mm, a
/// common fab's comfortable minimum spacing for outer layers.
pub const DEFAULT_GAP: Coord = 150_000;

/// How far the impedance can be off for the shape and Dk given, as the window says it.
pub const ACCURACY: &str = "1 %";

/// The Dk of a solder mask that does not state one: the middle of what makers of liquid mask give.
const MASK_DK: f64 = 3.5;

/// A named impedance target, such as "50R" single ended or "90R USB" differential.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ImpedanceProfile {
    pub name: String,
    /// Edge-coupled pair; the target is the differential impedance.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub differential: bool,
    /// Target impedance, ohms.
    pub target: f64,
    /// A differential profile's fixed edge-to-edge gap. Without one (and without `gap_ratio`) the
    /// pair is solved at [`DEFAULT_GAP`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<Coord>,
    /// The gap as a multiple of the solved width (2.0 for gap = 2 w), used when `gap` is unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_ratio: Option<f64>,
    /// Surface tracks are covered by the stack's solder mask.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solder_mask: bool,
    /// Layers set by hand. Every other signal layer uses the references of [`default_refs`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<ProfileLayer>,
}

/// One signal layer's settings in a profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileLayer {
    pub layer: Layer,
    /// Not routed with this profile.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// The reference plane above; none means nothing above (a surface microstrip).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_ref: Option<Layer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_ref: Option<Layer>,
}

/// The transmission line a signal layer and its references make.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Structure {
    Microstrip,
    Stripline,
}

/// A profile solved on one layer. Lengths in nm; `z` is what the rounded width (and gap) achieve.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Solved {
    pub layer: Layer,
    pub name: String,
    pub top_ref: Option<Layer>,
    pub bottom_ref: Option<Layer>,
    pub structure: Structure,
    /// Dielectric between the track and the reference above / below.
    pub h_top: Coord,
    pub h_bottom: Coord,
    /// Thickness-weighted Dk of that dielectric.
    pub dk: f64,
    pub copper: Coord,
    pub width: Coord,
    pub gap: Option<Coord>,
    pub z: f64,
    /// For a pair, each track's own single-ended impedance.
    pub z_single: f64,
    /// No plane is next to the layer, and nobody picked its references: what the width rests on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// A layer the profile could not be solved on, and why.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Unsolved {
    pub layer: Layer,
    pub name: String,
    pub error: String,
}

/// The layer and default references of every signal layer, top to bottom.
fn signal_layers(stack: &LayerStack) -> Vec<(usize, Layer)> {
    stack.layers.iter().enumerate().filter_map(|(i, l)| (l.kind == StackKind::Signal).then_some((i, l.layer?))).collect()
}

fn is_copper(k: StackKind) -> bool {
    matches!(k, StackKind::Signal | StackKind::Plane)
}

/// The copper layer next to stack row `i` on each side, and the nearest plane on each side.
fn beside(stack: &LayerStack, i: usize) -> [[Option<&StackLayer>; 2]; 2] {
    let (up, down) = (stack.layers[..i].iter().rev(), stack.layers[i + 1..].iter());
    let plane = |l: &&StackLayer| l.kind == StackKind::Plane;
    [[up.clone().find(|l| is_copper(l.kind)), down.clone().find(|l| is_copper(l.kind))], [up.clone().find(plane), down.clone().find(plane)]]
}

/// The references of stack row `i` when nobody picked them: the nearest plane above and below. With
/// no plane at all, as on 2 layers, the copper layers next to it.
pub fn default_refs(stack: &LayerStack, i: usize) -> (Option<Layer>, Option<Layer>) {
    let [next, planes] = beside(stack, i);
    let [up, down] = if planes == [None, None] { next } else { planes };
    (up.and_then(|l| l.layer), down.and_then(|l| l.layer))
}

/// What to know about a width that rests on [`default_refs`], when no plane is next to the layer.
fn no_plane(stack: &LayerStack, i: usize) -> Option<String> {
    let [next, planes] = beside(stack, i);
    let names = |v: [Option<&StackLayer>; 2]| v.into_iter().flatten().map(|l| l.name.as_str()).collect::<Vec<_>>().join(" and ");
    if next.into_iter().flatten().any(|l| l.kind == StackKind::Plane) || next == [None, None] {
        return None;
    }
    let (name, next) = (&stack.layers[i].name, names(next));
    Some(if planes == [None, None] {
        format!("no plane beside {name}: this width is right only where ground is poured on {next} along the whole track")
    } else {
        format!("no plane beside {name}: this width is for {}, further away. If {next} is poured with ground, make it a plane or pick it as the reference", names(planes))
    })
}

/// Height and weighted Dk of everything between stack rows `a` and `b` (exclusive). Copper in
/// between counts as height with the neighbouring Dk.
fn between(stack: &LayerStack, a: usize, b: usize) -> Result<(f64, f64), String> {
    let (lo, hi) = (a.min(b), a.max(b));
    let (mut h, mut dk_h, mut dk_sum) = (0.0, 0.0, 0.0);
    for l in &stack.layers[lo + 1..hi] {
        let t = l.thickness as f64 / 1e6;
        h += t;
        if l.kind == StackKind::Dielectric {
            let dk = l.dielectric_constant.ok_or_else(|| format!("dielectric \"{}\" has no Dk: set it with pcb.stackup.layer {{\"layer\": \"{}\", \"dk\": 4.3}}", l.name, l.name))?;
            dk_h += t;
            dk_sum += dk * t;
        }
    }
    if dk_h <= 0.0 {
        return Err("no dielectric between the layer and its reference".into());
    }
    Ok((h, dk_sum / dk_h))
}

/// One layer's geometry, in mm.
#[derive(Clone, Copy)]
struct Geo {
    structure: Structure,
    /// Dielectric above and below, and its Dk over both.
    h1: f64,
    h2: f64,
    er: f64,
    /// The cross-section, without the width and gap.
    line: Section,
}

impl Geo {
    fn z(&self, w: f64, gap: Option<f64>) -> f64 {
        Section { w, gap: gap.map(|g| g.max(0.001)), ..self.line }.z()
    }
}

/// The narrowest and the widest track tried, mm.
const REACH: (f64, f64) = (0.001, 20.0);

/// The width in [`REACH`] where `over`, ohms above the target, falls through zero, looking from
/// `start`. None when it does not.
fn width(start: f64, over: impl Fn(f64) -> f64) -> Option<f64> {
    let at = |x: f64| (x, over(x.exp()));
    let (lo, hi) = (REACH.0.ln(), REACH.1.ln());
    let mut a = at(start.ln().clamp(lo, hi));
    let wider = a.1 > 0.0;
    let mut b = loop {
        let next = at((a.0 + if wider { 1.4 } else { -1.4 }).clamp(lo, hi));
        if (next.1 > 0.0) != wider {
            break next;
        }
        if next.0 == lo || next.0 == hi {
            return None;
        }
        a = next;
    };
    // False position, halving the end that stays (the Illinois rule).
    for _ in 0..60 {
        let c = at((a.0 * b.1 - b.0 * a.1) / (b.1 - a.1));
        if c.1.abs() < 1e-4 || (a.0 - b.0).abs() < 1e-6 {
            return Some(c.0.exp());
        }
        if (c.1 > 0.0) == (b.1 > 0.0) { a.1 /= 2.0 } else { a = b }
        b = c;
    }
    Some(b.0.exp())
}

impl ImpedanceProfile {
    /// The pair's gap for width `w` (mm), in mm: the fixed gap, else the ratio, else [`DEFAULT_GAP`].
    fn gap_mm(&self, w: f64) -> f64 {
        match (self.gap, self.gap_ratio) {
            (Some(g), _) => g as f64 / 1e6,
            (None, Some(r)) if r > 0.0 => r * w,
            _ => DEFAULT_GAP as f64 / 1e6,
        }
    }
}

fn row_of(stack: &LayerStack, l: Layer) -> Option<usize> {
    stack.layers.iter().position(|x| x.layer == Some(l))
}

/// What covers stack row `si` on its side without a reference (`up` is toward the top), its
/// thickness in mm and Dk. For an outer layer that is the solder mask, when `mask` asks for it:
/// [`DEFAULT_MASK`] when the stack lists no mask layers. For an inner one, the board, with Dk `er` where it has none.
fn cover(stack: &LayerStack, si: usize, up: bool, mask: bool, er: f64) -> Option<(f64, f64)> {
    let side = if up { &stack.layers[..si] } else { &stack.layers[si + 1..] };
    let mm = |l: &StackLayer| l.thickness as f64 / 1e6;
    if side.iter().any(|l| is_copper(l.kind)) {
        let board = side.iter().filter(|l| l.kind == StackKind::Dielectric);
        let (h, sum) = board.map(|l| (mm(l), l.dielectric_constant.unwrap_or(er))).fold((0.0, 0.0), |a, (t, dk)| (a.0 + t, a.1 + t * dk));
        return (h > 0.0).then(|| (h, sum / h));
    }
    match side.iter().find(|l| l.kind == StackKind::SolderMask) {
        _ if !mask => None,
        Some(l) => (l.thickness > 0).then(|| (mm(l), l.dielectric_constant.unwrap_or(MASK_DK))),
        None => (!stack.has_masks()).then_some((DEFAULT_MASK as f64 / 1e6, MASK_DK)),
    }
}

/// The structure stack row `si` makes with references `top` and `bot`.
fn geometry(stack: &LayerStack, si: usize, top: Option<Layer>, bot: Option<Layer>, mask: bool) -> Result<Geo, String> {
    let find = |r: Layer, above: bool| -> Result<usize, String> {
        let i = row_of(stack, r).filter(|&i| is_copper(stack.layers[i].kind)).ok_or_else(|| format!("reference {r:?} is not a copper layer of the stack"))?;
        if above != (i < si) {
            return Err(format!("reference {r:?} is not {} the layer", if above { "above" } else { "below" }));
        }
        Ok(i)
    };
    // Copper has some thickness: none at all would put its two faces in one place.
    let t = (stack.layers[si].thickness as f64 / 1e6).max(0.001);
    let up = top.map(|r| find(r, true).and_then(|i| between(stack, i, si))).transpose()?;
    let down = bot.map(|r| find(r, false).and_then(|i| between(stack, si, i))).transpose()?;
    let microstrip = |(h, er): (f64, f64), up: bool| {
        let mask = cover(stack, si, up, mask, er);
        Geo { structure: Structure::Microstrip, h1: if up { 0.0 } else { h }, h2: if up { h } else { 0.0 }, er, line: Section { w: 0.0, t, h, er, top: None, mask, gap: None } }
    };
    Ok(match (up, down) {
        (Some((h1, e1)), Some((h2, e2))) => {
            Geo { structure: Structure::Stripline, h1, h2, er: (e1 * h1 + e2 * h2) / (h1 + h2), line: Section { w: 0.0, t, h: h2, er: e2, top: Some((h1, e1)), mask: None, gap: None } }
        }
        (Some(above), None) => microstrip(above, false),
        (None, Some(below)) => microstrip(below, true),
        (None, None) => return Err("no reference plane: give it a top_ref or bottom_ref".into()),
    })
}

/// The narrowest width step the solver reports, nm.
const STEP: Coord = 100;

/// How long a signal takes along one millimetre of a track `width` wide on `layer`, in ps, with the
/// nearest copper above and below as its references: `sqrt(effective Dk) / c`. A surface track is
/// taken as bare copper, as in a profile without `solder_mask`. The error says what the stack lacks.
pub fn ps_per_mm(stack: &LayerStack, layer: Layer, width: Coord) -> Result<f64, String> {
    /// The speed of light, mm per ps.
    const C: f64 = 0.299_792_458;
    let si = row_of(stack, layer).ok_or_else(|| format!("the layer stack does not list {} (Layer Stack Manager, or pcb.stackup)", layer.word()))?;
    let (top, bot) = default_refs(stack, si);
    let line = Section { w: (width as f64 / 1e6).max(REACH.0), ..geometry(stack, si, top, bot, false)?.line };
    Ok(line.effective_dk().sqrt() / C)
}

/// Solve `p` on every signal layer of `stack` it routes on, top to bottom.
pub fn solve(stack: &LayerStack, p: &ImpedanceProfile) -> Vec<Result<Solved, Unsolved>> {
    signal_layers(stack).into_iter().filter_map(|(si, layer)| solve_on(stack, p, si, layer)).collect()
}

/// [`solve`] for the signal layer at stack row `si`. None when the profile leaves it out.
fn solve_on(stack: &LayerStack, p: &ImpedanceProfile, si: usize, layer: Layer) -> Option<Result<Solved, Unsolved>> {
    let set = p.layers.iter().find(|x| x.layer == layer);
    if set.is_some_and(|x| x.off) {
        return None;
    }
    let (top, bot) = set.map_or_else(|| default_refs(stack, si), |x| (x.top_ref, x.bottom_ref));
    let name = stack.layers[si].name.clone();
    let fail = |error: String| Some(Err(Unsolved { layer, name: name.clone(), error }));
    let g = match geometry(stack, si, top, bot, p.solder_mask) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };
    // Impedance falls as the width grows.
    let zw = |w: f64| g.z(w, p.differential.then(|| p.gap_mm(w)));
    let Some(width) = width(g.line.h, |w| zw(w) - p.target) else {
        return fail(format!("{:.0} ohm is out of reach on this layer ({:.0} to {:.0} ohm): change the target{} or the dielectric", p.target, zw(REACH.1), zw(REACH.0), if p.differential { ", the gap" } else { "" }));
    };
    let width = (width * 1e6 / STEP as f64).round() as Coord * STEP;
    let wmm = width as f64 / 1e6;
    let gap_nm = p.differential.then(|| p.gap.unwrap_or_else(|| (p.gap_mm(wmm) * 1e6 / STEP as f64).round() as Coord * STEP));
    let nm = |x: f64| (x * 1e6).round() as Coord;
    Some(Ok(Solved {
        layer,
        name,
        top_ref: top,
        bottom_ref: bot,
        structure: g.structure,
        h_top: nm(g.h1),
        h_bottom: nm(g.h2),
        dk: (g.er * 1000.0).round() / 1000.0,
        copper: stack.layers[si].thickness,
        width,
        gap: gap_nm,
        z: round2(g.z(wmm, gap_nm.map(|x| x as f64 / 1e6))),
        z_single: round2(g.z(wmm, None)),
        warning: if set.is_none() { no_plane(stack, si) } else { None },
    }))
}

/// The differential impedance (ohms) of a pair of `width` and `gap` tracks on `layer`, with the
/// references and solder mask of `profile`, or the nearest planes and the mask without one. None
/// when the layer has no reference plane.
pub fn pair_ohms(stack: &LayerStack, profile: Option<&ImpedanceProfile>, layer: Layer, width: Coord, gap: Coord) -> Option<f64> {
    let si = row_of(stack, layer)?;
    let set = profile.and_then(|p| p.layers.iter().find(|x| x.layer == layer));
    let (top, bot) = set.map_or_else(|| default_refs(stack, si), |x| (x.top_ref, x.bottom_ref));
    let g = geometry(stack, si, top, bot, profile.is_none_or(|p| p.solder_mask)).ok()?;
    Some(round2(g.z(width as f64 / 1e6, Some(gap as f64 / 1e6))))
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// The width and gap profile `name` sets on `layer`, for Width and DiffPairsRouting rules that
/// reference it. None when there is no such profile or it cannot be solved there.
pub fn resolve(stack: &LayerStack, profiles: &[ImpedanceProfile], name: &str, layer: Layer) -> Option<(Coord, Option<Coord>)> {
    let p = profiles.iter().find(|p| p.name.eq_ignore_ascii_case(name))?;
    let (si, _) = signal_layers(stack).into_iter().find(|(_, l)| *l == layer)?;
    solve_on(stack, p, si, layer)?.ok().map(|s| (s.width, s.gap))
}

/// 64 bit FNV-1a of `text` from `basis`.
fn fnv(basis: u64, text: &str) -> u64 {
    text.bytes().fold(basis, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// The GUID a profile goes by in Altium files we write: fixed by its name, so every export of
/// the same board gives the same id.
pub fn profile_guid(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    let (a, b) = (fnv(0xcbf2_9ce4_8422_2325, &name), fnv(0x6c62_272e_07bb_0142, &name));
    format!("{{{:08X}-{:04X}-{:04X}-{:04X}-{:012X}}}", a >> 32, (a >> 16) & 0xFFFF, a & 0xFFFF, b >> 48, b & 0xFFFF_FFFF_FFFF)
}

/// Our own key on a rule from Altium, beside Altium's: what its sizes were worked out for, as
/// `layer:hash` for each signal layer. Where the board still gives the same hash Altium's sizes
/// stand; elsewhere the rule asks for ours.
pub const BASIS: &str = "IMPEDANCEBASIS";

/// What `p` is solved from on each signal layer, as [`BASIS`] has it: the geometry and the
/// profile's own numbers. Without a geometry it is the whole stack, as any change to it may matter.
/// Boards are saved with these hashes, so the text they are made from never changes: on every
/// saved board that would put our sizes in place of Altium's. So it has no `{:?}` and no message.
fn basis(stack: &LayerStack, p: &ImpedanceProfile) -> Vec<(Layer, String)> {
    let layers = signal_layers(stack);
    let last = stack.layers.iter().rev().find(|l| is_copper(l.kind)).and_then(|l| l.layer);
    let place = |l: Layer| match l {
        l if Some(l) == last => "BOTTOM".into(),
        Layer::Copper(0) => "TOP".into(),
        Layer::Copper(n) => format!("MID{n}"),
        _ => "OTHER".into(),
    };
    let one = |(si, layer): (usize, Layer)| {
        let set = p.layers.iter().find(|x| x.layer == layer);
        let (top, bot) = set.map_or_else(|| default_refs(stack, si), |x| (x.top_ref, x.bottom_ref));
        let nm = |x: f64| (x * 1e6).round();
        let from = match geometry(stack, si, top, bot, p.solder_mask) {
            _ if set.is_some_and(|x| x.off) => "off".into(),
            // All that the solver reads, one by one: a new number in it must find its place here.
            Ok(Geo { line: Section { w: _, t, h, er, top, mask, gap: _ }, .. }) => {
                let layer = |l: Option<(f64, f64)>| l.map_or("none".into(), |(h, er)| format!("{} {er:.3}", nm(h)));
                format!("{} {} {er:.3} {} {}", nm(t), nm(h), layer(top), layer(mask))
            }
            Err(_) => {
                let row = |l: &StackLayer| format!("{} {} {}", if is_copper(l.kind) { "copper" } else { "board" }, l.thickness, l.dielectric_constant.map_or("none".into(), |dk| format!("{dk:.3}")));
                let rows = stack.layers.iter().filter(|l| is_copper(l.kind) || l.kind == StackKind::Dielectric).map(row);
                rows.chain([top, bot].map(|r| r.map_or("none".into(), place))).collect::<Vec<_>>().join(" ")
            }
        };
        let hash = fnv(0xcbf2_9ce4_8422_2325, &format!("{from} {:.3} {} {} {}", p.target, if p.differential { "pair" } else { "single" }, p.gap.map_or("none".into(), |g| g.to_string()), p.gap_ratio.map_or("none".into(), |x| format!("{x:.3}"))));
        (layer, format!("{}:{hash:016x}", place(layer)))
    };
    layers.into_iter().map(one).collect()
}

fn named<'a>(rule: &Rule, profiles: &'a [ImpedanceProfile]) -> Option<&'a ImpedanceProfile> {
    let name = rule.get("IMPEDANCEPROFILE")?;
    profiles.iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

/// Whether Altium worked out `rule`'s sizes from a profile of its own (one with our id is from a
/// file we wrote, whose sizes nobody worked out).
fn from_altium(rule: &Rule, profiles: &[ImpedanceProfile]) -> bool {
    rule.get("IMPEDANCEPROFILEDRIVEN").is_some_and(|v| v.eq_ignore_ascii_case("TRUE"))
        && rule.get("IMPEDANCEPROFILEID").is_some_and(|id| !profiles.iter().any(|p| id.eq_ignore_ascii_case(&profile_guid(&p.name))))
}

/// The layers where the sizes Altium worked out for `rule` still stand, as another solver's answer
/// differs by a few micrometres: those where the profile `p` it names is solved from the same
/// numbers as then. All of them for a rule whose [`BASIS`] is not known.
fn altiums(rule: &Rule, stack: &LayerStack, profiles: &[ImpedanceProfile], p: &ImpedanceProfile) -> Vec<Layer> {
    let target = rule.get("IMPEDANCEPROFILEVALUE").and_then(|v| v.trim().parse::<f64>().ok());
    if !from_altium(rule, profiles) || !target.is_some_and(|z| (z - p.target).abs() < 0.01) {
        return vec![];
    }
    let known = rule.get(BASIS);
    basis(stack, p).into_iter().filter(|(_, b)| known.is_none_or(|k| k.split(' ').any(|k| k == b))).map(|(l, _)| l).collect()
}

/// The [`BASIS`] of `rule` on this board, for a rule Altium worked out the sizes of.
pub fn basis_of(rule: &Rule, stack: &LayerStack, profiles: &[ImpedanceProfile]) -> Option<String> {
    let p = named(rule, profiles).filter(|_| from_altium(rule, profiles))?;
    Some(basis(stack, p).into_iter().map(|(_, b)| b).collect::<Vec<_>>().join(" "))
}

/// The solved widths and gaps `rule` asks for, by layer: its impedance profile's, where the profile
/// can be solved and the sizes Altium worked out do not stand. On other layers the rule's own hold.
pub fn asked(rule: &Rule, stack: &LayerStack, profiles: &[ImpedanceProfile]) -> Vec<Solved> {
    let Some(p) = named(rule, profiles) else { return vec![] };
    let stand = altiums(rule, stack, profiles, p);
    if signal_layers(stack).iter().all(|(_, l)| stand.contains(l)) {
        return vec![];
    }
    solve(stack, p).into_iter().flatten().filter(|s| !stand.contains(&s.layer)).collect()
}

/// Where the sizes a rule from Altium asks for on a layer come from.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// Altium worked them out, and what it did so from is unchanged.
    Altium,
    /// Our solution: width and gap.
    Ours(Coord, Option<Coord>),
    /// Altium's, though they are for another stack or profile: ours cannot be solved, and why.
    Stale(String),
}

/// The [`Source`] of `rule`'s sizes on each signal layer, for a rule whose sizes came from Altium.
pub fn sources(rule: &Rule, stack: &LayerStack, profiles: &[ImpedanceProfile]) -> Vec<(Layer, Source)> {
    let Some(name) = rule.get("IMPEDANCEPROFILE").filter(|_| from_altium(rule, profiles)) else { return vec![] };
    let p = named(rule, profiles);
    let stand = p.map(|p| altiums(rule, stack, profiles, p)).unwrap_or_default();
    let solved = p.map(|p| solve(stack, p));
    let of = |l: Layer| match &solved {
        _ if stand.contains(&l) => Source::Altium,
        None => Source::Stale(format!("the board has no impedance profile {name}")),
        Some(all) => all.iter().find_map(|s| match s {
            Ok(s) if s.layer == l => Some(Source::Ours(s.width, s.gap)),
            Err(e) if e.layer == l => Some(Source::Stale(e.error.clone())),
            _ => None,
        }).unwrap_or_else(|| Source::Stale("the profile is off there".into())),
    };
    signal_layers(stack).into_iter().map(|(_, l)| (l, of(l))).collect()
}

/// A profile name not yet on the board: `base`, then `base 2`, `base 3`...
pub fn fresh_name(profiles: &[ImpedanceProfile], base: &str) -> String {
    (1..).map(|n| if n == 1 { base.to_string() } else { format!("{base} {n}") }).find(|n| !profiles.iter().any(|p| p.name.eq_ignore_ascii_case(n))).unwrap_or_default()
}

/// Parse a target such as `50`, `"90R"`, `"90 ohm"` or `"100Ω"`.
pub fn parse_target(s: &str) -> Option<f64> {
    let t = s.trim().to_ascii_lowercase();
    let t = t.trim_end_matches("ohms").trim_end_matches("ohm").trim_end_matches('r').trim_end_matches('Ω').trim();
    t.parse::<f64>().ok().filter(|z| *z > 0.0 && z.is_finite())
}

/// An impedance target as shown on a differential pair mark, such as `"100Ω"`.
pub fn target_label(ohms: f64) -> String {
    let z = (ohms * 100.0).round() / 100.0;
    format!("{z}Ω")
}

/// The target on a directive or blanket's `Impedance` parameter, such as `"90R diff"`.
pub fn param_target(params: &[crate::Param]) -> Option<f64> {
    let value = crate::param(params, "Impedance")?;
    parse_target(value.split_whitespace().next()?)
}

/// The label shown for a directive or blanket's `Impedance` parameter, if it names one.
pub fn param_label(params: &[crate::Param]) -> Option<String> {
    param_target(params).map(target_label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cu(n: u8, kind: StackKind, t: Coord) -> StackLayer {
        StackLayer { layer: Some(Layer::Copper(n)), name: format!("L{}", n + 1), kind, thickness: t, material: "Copper".into(), dielectric_constant: None, ply: None, altium: None }
    }
    fn diel(t: Coord, dk: f64) -> StackLayer {
        StackLayer { layer: None, name: "Diel".into(), kind: StackKind::Dielectric, thickness: t, material: "FR-4".into(), dielectric_constant: Some(dk), ply: None, altium: None }
    }
    const OZ: Coord = 35_000;

    /// Top Layer over a ground plane 0.2 mm below, then a stripline between two planes.
    fn four_layer() -> LayerStack {
        LayerStack {
            layers: vec![
                cu(0, StackKind::Signal, OZ),
                diel(200_000, 4.3),
                cu(1, StackKind::Plane, OZ),
                diel(200_000, 4.3),
                cu(2, StackKind::Signal, OZ / 2),
                diel(200_000, 4.3),
                cu(3, StackKind::Plane, OZ),
                diel(200_000, 4.3),
                cu(4, StackKind::Signal, OZ),
            ],
        }
    }

    fn profile(target: f64, differential: bool) -> ImpedanceProfile {
        ImpedanceProfile { name: "p".into(), differential, target, ..Default::default() }
    }

    #[test]
    fn a_signal_is_slower_between_planes_than_on_an_outer_layer() {
        let mut s = four_layer();
        // sqrt(4.3) / c.
        let inner = ps_per_mm(&s, Layer::Copper(2), 200_000).unwrap();
        assert!((inner - 6.917).abs() < 0.001, "{inner}");
        let outer = ps_per_mm(&s, Layer::Copper(0), 200_000).unwrap();
        assert!(outer > 5.5 && outer < 6.2, "{outer}");
        assert!(ps_per_mm(&s, Layer::Copper(0), 1_000_000).unwrap() > outer, "a wide track has more of its field in the board");
        s.layers[1].dielectric_constant = None;
        assert!(ps_per_mm(&s, Layer::Copper(0), 200_000).unwrap_err().contains("no Dk"));
        assert!(ps_per_mm(&s, Layer::Copper(9), 200_000).unwrap_err().contains("does not list"));
    }

    #[test]
    fn fifty_ohm_microstrip_on_0_2mm_fr4_is_about_0_36mm() {
        let r = solve(&four_layer(), &profile(50.0, false));
        let top = r[0].as_ref().unwrap();
        assert_eq!(top.structure, Structure::Microstrip);
        assert_eq!(top.bottom_ref, Some(Layer::Copper(1)));
        let w = top.width as f64 / 1e6;
        assert!((w - 0.361).abs() < 0.002, "width {w}");
        assert!((top.z - 50.0).abs() < 0.02, "z {}", top.z);
        // IPC-2141's cruder closed form, 87/sqrt(er+1.41) ln(5.98h/(0.8w+t)), solved for 50 ohm,
        // gives 0.335 mm: within its own stated accuracy of the same answer.
        let ipc = ((5.98 * 0.2) / (50.0 / (87.0 / (4.3f64 + 1.41).sqrt())).exp() - 0.035) / 0.8;
        assert!((w - ipc).abs() / ipc < 0.15, "ipc {ipc} vs {w}");
    }

    /// Multi-CB prints 245 um for 50 ohm on its 4-layer build, under the mask its drawing shows.
    #[test]
    fn a_fabs_published_width_comes_out() {
        let mut s = LayerStack { layers: vec![cu(0, StackKind::Signal, OZ), diel(140_000, 4.0), cu(1, StackKind::Plane, OZ)] };
        let width = |s: &LayerStack, solder_mask| solve(s, &ImpedanceProfile { solder_mask, ..profile(50.0, false) })[0].as_ref().unwrap().width;
        assert!((width(&s, false) - 260_000).abs() < 1000, "bare {}", width(&s, false));
        s.layers.insert(0, StackLayer { name: "Top Solder".into(), kind: StackKind::SolderMask, ..diel(20_000, 3.5) });
        assert!((width(&s, true) - 245_000).abs() < 5000, "masked {}", width(&s, true));
    }

    #[test]
    fn solder_mask_is_optional_and_only_covers_surface_layers() {
        let mut s = four_layer();
        let mask = |n: &str| StackLayer { name: n.into(), kind: StackKind::SolderMask, ..diel(20_000, 3.5) };
        s.layers.insert(0, mask("Top Solder"));
        s.layers.push(mask("Bottom Solder"));
        let bare = solve(&s, &profile(50.0, false));
        let mut p = profile(50.0, false);
        p.solder_mask = true;
        let coated = solve(&s, &p);
        let (b0, c0) = (bare[0].as_ref().unwrap(), coated[0].as_ref().unwrap());
        assert_eq!(b0.width, solve(&four_layer(), &profile(50.0, false))[0].as_ref().unwrap().width);
        // 20 um of mask takes about 1.6 ohm off, so the track gets narrower.
        assert!((0.93..0.97).contains(&(c0.width as f64 / b0.width as f64)), "{} vs {}", c0.width, b0.width);
        assert_eq!(coated[1].as_ref().unwrap().width, bare[1].as_ref().unwrap().width);
        assert_eq!(coated[2].as_ref().unwrap().width, c0.width, "the bottom mirrors the top");
        // Without mask layers it is the usual 10 um. A mask of no thickness is none.
        let thin = solve(&four_layer(), &p)[0].as_ref().unwrap().width;
        assert!(c0.width < thin && thin < b0.width);
        s.layers[0].thickness = 0;
        assert_eq!(solve(&s, &p)[0].as_ref().unwrap().width, b0.width);
    }

    #[test]
    fn ninety_ohm_differential_microstrip() {
        // No gap given: the pair is solved at the 0.15 mm default, not gap = width.
        let r = solve(&four_layer(), &profile(90.0, true));
        let top = r[0].as_ref().unwrap();
        let w = top.width as f64 / 1e6;
        assert_eq!(top.gap, Some(DEFAULT_GAP));
        assert!((top.z - 90.0).abs() < 0.3, "z {}", top.z);
        // Coupling lowers the pair below twice a single track.
        assert!(top.z_single > 50.0 && top.z_single < 65.0, "z single {}", top.z_single);
        assert!((0.24..0.29).contains(&w), "width {w}");
        // A wider fixed gap couples less, so the tracks must be wider for the same target.
        let mut p = profile(90.0, true);
        p.gap = Some(300_000);
        let loose = solve(&four_layer(), &p)[0].clone().unwrap();
        assert!(loose.width > top.width && loose.gap == Some(300_000));
        // A ratio sets the gap from the solved width (gap = width at 1.0, as the old default).
        p.gap = None;
        p.gap_ratio = Some(1.0);
        let even = solve(&four_layer(), &p)[0].clone().unwrap();
        assert!((0.33..0.40).contains(&(even.width as f64 / 1e6)) && even.gap == Some(even.width), "{even:?}");
        assert!((even.z - 90.0).abs() < 0.3, "z {}", even.z);
    }

    #[test]
    fn inner_layers_are_striplines_and_outer_layers_mirror() {
        let r = solve(&four_layer(), &profile(50.0, false));
        assert_eq!(r.len(), 3);
        let mid = r[1].as_ref().unwrap();
        assert_eq!(mid.structure, Structure::Stripline);
        assert_eq!((mid.top_ref, mid.bottom_ref), (Some(Layer::Copper(1)), Some(Layer::Copper(3))));
        assert!(mid.width < r[0].as_ref().unwrap().width);
        assert!((mid.z - 50.0).abs() < 0.2);
        assert_eq!(r[2].as_ref().unwrap().width, r[0].as_ref().unwrap().width);
        // A thicker dielectric needs a wider track.
        let mut s = four_layer();
        s.layers[1].thickness = 300_000;
        assert!(solve(&s, &profile(50.0, false))[0].as_ref().unwrap().width > r[0].as_ref().unwrap().width);
        assert_eq!(resolve(&four_layer(), &[profile(50.0, false)], "P", Layer::Copper(2)), Some((mid.width, None)));
    }

    /// Signal, plane, two signals, plane, signal: the inner layers sit between the two planes, not
    /// between the plane and each other.
    #[test]
    fn the_reference_is_the_nearest_plane() {
        let kinds = [StackKind::Signal, StackKind::Plane, StackKind::Signal, StackKind::Signal, StackKind::Plane, StackKind::Signal];
        let stack = |kinds: &[StackKind]| LayerStack { layers: kinds.iter().enumerate().flat_map(|(n, k)| [diel(200_000, 4.3), cu(n as u8, *k, OZ)]).skip(1).collect() };
        let refs = |s: &LayerStack| solve(s, &profile(50.0, false)).into_iter().map(|r| r.unwrap()).map(|r| (r.top_ref, r.bottom_ref, r.warning.is_some())).collect::<Vec<_>>();
        let l = |n| Some(Layer::Copper(n));
        let six = stack(&kinds);
        assert_eq!(refs(&six), [(None, l(1), false), (l(1), l(4), false), (l(1), l(4), false), (l(4), None, false)]);
        // Taking the signal layer next to it for a plane made the track too narrow.
        let mut near = profile(50.0, false);
        near.layers.push(ProfileLayer { layer: Layer::Copper(2), off: false, top_ref: l(1), bottom_ref: l(3) });
        let (far, near) = (solve(&six, &profile(50.0, false)), solve(&six, &near));
        assert!(far[1].as_ref().unwrap().width > near[1].as_ref().unwrap().width * 11 / 10);
        assert_eq!(near[1].as_ref().unwrap().warning, None, "its references were picked");

        // Planes further away, and no plane at all.
        use StackKind::{Plane, Signal};
        let far = stack(&[Signal, Signal, Plane, Signal]);
        assert_eq!(refs(&far), [(None, l(2), true), (None, l(2), false), (l(2), None, false)]);
        let w = solve(&far, &profile(50.0, false))[0].as_ref().unwrap().warning.clone().unwrap();
        assert!(w.contains("no plane beside L1") && w.contains("for L3") && w.contains("If L2 is poured"), "{w}");
        let two = stack(&[Signal, Signal]);
        assert_eq!(refs(&two), [(None, l(1), true), (l(0), None, true)]);
        assert!(solve(&two, &profile(50.0, false))[0].as_ref().unwrap().warning.as_ref().unwrap().contains("poured on L2"));
    }

    /// With a plane on one side only, an inner track has board on the other side, not air.
    #[test]
    fn an_inner_layer_with_one_plane_is_inside_the_board() {
        let s = LayerStack { layers: vec![cu(0, StackKind::Plane, OZ), diel(200_000, 4.3), cu(1, StackKind::Signal, OZ), diel(1_000_000, 4.3), cu(2, StackKind::Signal, OZ)] };
        let r = solve(&s, &profile(50.0, false));
        let inner = r[0].as_ref().unwrap();
        let outside = solve(&four_layer(), &profile(50.0, false))[0].as_ref().unwrap().width;
        assert_eq!((inner.structure, inner.top_ref, inner.bottom_ref), (Structure::Microstrip, Some(Layer::Copper(0)), None));
        assert!(inner.width < outside * 9 / 10, "{} vs {outside}", inner.width);
    }

    /// These hashes are in saved boards. If this test fails, a rule from Altium on each of them now
    /// asks for our sizes without a word: put the text the hashes are made from back as it was.
    #[test]
    fn the_basis_in_saved_boards_stays_the_same() {
        let mut s = four_layer();
        s.layers.insert(0, StackLayer { name: "Top Solder".into(), kind: StackKind::SolderMask, ..diel(20_000, 3.5) });
        let p = ImpedanceProfile { solder_mask: true, gap: Some(150_000), gap_ratio: Some(1.5), ..profile(90.0, true) };
        let of = |p: &ImpedanceProfile| basis(&s, p).into_iter().map(|b| b.1).collect::<Vec<_>>().join(" ");
        assert_eq!(of(&p), "TOP:755e5505c4cdf3a7 MID2:22c7d241f872ccc3 BOTTOM:7e9a40e72662747f");
        // One layer off, one whose reference is on the wrong side, and one without any.
        let mut p = profile(50.0, false);
        let on = |n, off, top_ref| ProfileLayer { layer: Layer::Copper(n), off, top_ref, bottom_ref: None };
        p.layers = vec![on(0, true, None), on(2, false, Some(Layer::Copper(3))), on(4, false, None)];
        assert_eq!(of(&p), "TOP:40672c9b7a96d03f MID2:b96dae2460860d71 BOTTOM:fa6d676306026b1e");
    }

    /// Every number the solver reads is in what Altium's sizes are held against.
    #[test]
    fn a_change_to_anything_the_solver_reads_changes_the_basis() {
        let mut s = four_layer();
        s.layers.insert(0, StackLayer { name: "Top Solder".into(), kind: StackKind::SolderMask, ..diel(20_000, 3.5) });
        let p = ImpedanceProfile { solder_mask: true, ..profile(50.0, false) };
        let changed = |s: &LayerStack, edit: &dyn Fn(&mut LayerStack)| {
            let mut new = s.clone();
            edit(&mut new);
            basis(s, &p).iter().zip(basis(&new, &p)).filter(|(a, b)| **a != *b).map(|(a, _)| a.0).collect::<Vec<_>>()
        };
        let l = |n| Layer::Copper(n);
        let dk = |i: usize, dk: f64| move |s: &mut LayerStack| s.layers[i].dielectric_constant = Some(dk);
        assert_eq!(changed(&s, &|s| s.layers[2].name = "Other".into()), []);
        // The mask, its thickness and its Dk, count on the layer it covers only.
        assert_eq!(changed(&s, &|s| s.layers[0].thickness = 30_000), [l(0)]);
        assert_eq!(changed(&s, &dk(0, 3.9)), [l(0)]);
        // Rows 4 and 6 are over and under the stripline. The mean Dk stays: only its split changes.
        let mut split = s.clone();
        dk(4, 4.0)(&mut split);
        dk(6, 4.6)(&mut split);
        let swap = |s: &mut LayerStack| {
            dk(4, 4.6)(s);
            dk(6, 4.0)(s);
        };
        assert_eq!(changed(&split, &swap), [l(2)]);
        // With a plane on one side only, the board on the other side counts.
        let one = LayerStack { layers: vec![cu(0, StackKind::Plane, OZ), diel(200_000, 4.3), cu(1, StackKind::Signal, OZ), diel(1_000_000, 4.3), cu(2, StackKind::Signal, OZ)] };
        assert!(changed(&one, &|s| s.layers[3].thickness = 500_000).contains(&l(1)));
        assert!(changed(&one, &dk(3, 3.8)).contains(&l(1)));
    }

    #[test]
    fn unsolvable_layers_say_why() {
        let mut p = profile(50.0, false);
        p.layers.push(ProfileLayer { layer: Layer::Copper(0), off: false, top_ref: None, bottom_ref: None });
        p.layers.push(ProfileLayer { layer: Layer::Copper(4), off: true, top_ref: None, bottom_ref: None });
        let r = solve(&four_layer(), &p);
        assert_eq!(r.len(), 2);
        assert!(r[0].as_ref().unwrap_err().error.contains("top_ref"));
        // Thick copper side by side: no width is narrow enough at this gap.
        let mut s = four_layer();
        s.layers[4].thickness = 4 * OZ;
        assert!(solve(&s, &profile(120.0, true))[1].as_ref().unwrap_err().error.contains("the gap or the dielectric"));
        let mut s = four_layer();
        s.layers[1].dielectric_constant = None;
        assert!(solve(&s, &profile(50.0, false))[0].as_ref().unwrap_err().error.contains("dk"));
        assert!(solve(&four_layer(), &profile(5000.0, false))[0].as_ref().unwrap_err().error.contains("out of reach"));
        assert_eq!(parse_target("90R"), Some(90.0));
        assert_eq!(parse_target(" 100 ohm"), Some(100.0));
        assert_eq!(parse_target("50Ω"), Some(50.0));
        assert_eq!(parse_target("x"), None);
    }
}
