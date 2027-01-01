//! Solder mask and paste openings as Altium has them.

use crate::pcb::nm;
use coppercraft_altium::pcb::{self as ap, PcbDoc, Primitive};
use coppercraft_model::expansion::Expansions;
use coppercraft_model::geom::{Coord, Polygon};
use coppercraft_model::outline::fill_ring;
use coppercraft_model::pcb::{Board, Component, Expansion, Item, Kind, Layer, NetId, OwnSettings, RegionKind, Rule, RuleKind, Sides, ViaMask};
use std::collections::{BTreeMap, BTreeSet};

/// Where Altium keeps the mask and paste settings of regions, fills, tracks and arcs.
pub(crate) const OPENINGS: &str = "ExtendedPrimitiveInformation";
/// How it says where an expansion comes from: `None`, `Rule` or `Manual`.
const MODES: [&str; 2] = ["SOLDERMASKEXPANSIONMODE", "PASTEMASKEXPANSIONMODE"];

pub(crate) fn of_via(v: &ap::Via) -> ViaMask {
    let (top, bottom) = v.tented();
    ViaMask { open: Sides { top: !top, bottom: !bottom }, expansion: (v.mask_from_rule() == Some(false)).then(|| nm(v.mask_expansion().0)), protection: None }
}

/// What the solder mask settings of `d` have that a board here cannot hold.
pub(crate) fn not_kept(d: &PcbDoc) -> Vec<String> {
    let mut out = vec![];
    let uneven = d.vias().iter().filter(|v| v.tented() == (false, false) && v.mask_from_rule() == Some(false) && v.mask_expansion().0 != v.mask_expansion().1).count();
    if uneven > 0 {
        out.push(format!("{uneven} via(s) have a different solder mask expansion on the bottom than on top, which is not imported: the top's is used on both sides, so check those openings in the bottom solder mask file"));
    }
    out
}

/// The sides solder mask rule `r` covers with mask. With no bottom key the top's is for both: the
/// one real file seen with a key has only the top's, and Altium's manual has one setting for
/// linked sides. Not checked in Altium.
pub(crate) fn tents(r: &Rule) -> Sides {
    let on = |k| r.get(k).map(|v| v.eq_ignore_ascii_case("TRUE"));
    let top = on("ISTENTINGTOP").unwrap_or(false);
    Sides { top, bottom: on("ISTENTINGBOTTOM").unwrap_or(top) }
}

/// Whether an enabled solder mask rule of `b` covers anything with mask.
pub(crate) fn any_tents(b: &Board) -> bool {
    b.rules.iter().any(|r| r.enabled() && r.kind() == RuleKind::SolderMaskExpansion && !tents(r).is_none())
}

/// Cover each via that follows the rules on the sides its rule tents. One with a mask of its own
/// keeps its setting, and so do pads. Returns what to tell the user.
pub(crate) fn tent_by_rule(d: &PcbDoc, b: &mut Board) -> Option<String> {
    if !any_tents(b) {
        return None;
    }
    let rules = Expansions::of(b);
    // The sides the mask leaves open on item `i`, where its rule closes one.
    let of = |i: &Item, part: Option<&Component>| -> Option<Sides> {
        let Kind::Via(v) = &i.kind else { return None };
        if d.vias().get(i.origin.as_ref()?.index as usize)?.mask_from_rule() == Some(false) {
            return None;
        }
        let shut = tents(rules.mask_rule(i, part)?);
        let shut = if part.is_some_and(|c| c.placement.mirror) { shut.swapped() } else { shut };
        let open = Sides { top: v.mask.open.top && !shut.top, bottom: v.mask.open.bottom && !shut.bottom };
        (open != v.mask.open).then_some(open)
    };
    let free: Vec<_> = b.items.iter().map(|i| of(i, None)).collect();
    let parts: Vec<Vec<_>> = b.components.iter().map(|c| c.footprint.items.iter().map(|i| of(i, Some(c))).collect()).collect();
    let mut n = 0;
    let mut set = |i: &mut Item, open: Sides| {
        if let Kind::Via(v) = &mut i.kind {
            (v.mask.open, n) = (open, n + 1);
        }
    };
    for (i, s) in free.into_iter().enumerate().filter_map(|(i, s)| Some((i, s?))) {
        set(&mut b.items[i], s);
    }
    for (c, i, s) in parts.into_iter().enumerate().flat_map(|(c, v)| v.into_iter().enumerate().filter_map(move |(i, s)| Some((c, i, s?)))) {
        set(&mut b.components[c].footprint.items[i], s);
    }
    Some(format!("a solder mask rule covers what it applies to with mask (Tented). {n} via(s) that follow it were covered here. Pads, and vias with a mask setting of their own, keep their own setting: check the solder mask files against Altium"))
}

/// A via whose mask expansion is the value its rule gives, and which follows the rule, is written
/// with that value as its own where Altium needs a covered via to have one. Read again, it follows
/// the rule as it did before.
pub(crate) fn rule_mask_not_manual(b: &mut Board) {
    let rules = Expansions::of(b);
    let same = |i: &Item, part: Option<&Component>| match &i.kind {
        Kind::Via(v) => {
            let Some(exp) = v.mask.expansion else { return false };
            let Some(rule) = rules.of_rules(i, part).mask else { return false };
            ap::nm_to_units(exp) == ap::nm_to_units(rule.max(-v.diameter))
        }
        _ => false,
    };
    let free: Vec<usize> = b.items.iter().enumerate().filter(|(_, i)| same(i, None)).map(|(k, _)| k).collect();
    let parts: Vec<(usize, usize)> = b.components.iter().enumerate().flat_map(|(c, part)| part.footprint.items.iter().enumerate().filter_map(move |(k, i)| same(i, Some(&**part)).then_some((c, k)))).collect();
    for k in free {
        if let Kind::Via(v) = &mut b.items[k].kind {
            v.mask.expansion = None;
        }
    }
    for (c, k) in parts {
        if let Kind::Via(v) = &mut b.components[c].footprint.items[k].kind {
            v.mask.expansion = None;
        }
    }
}

/// Altium keeps in each pad and via the expansion it last worked out from the rules, and its own
/// fab files use that where the rule is now switched off. No enabled rule gives it here, so each
/// takes it as its own. Returns what to tell the user.
pub(crate) fn keep_worked_out(d: &PcbDoc, b: &mut Board) -> Option<String> {
    let off: Vec<_> = b.rules.iter().filter(|r| !r.enabled() && [RuleKind::SolderMaskExpansion, RuleKind::PasteMaskExpansion].contains(&r.kind())).collect();
    let has = |k: RuleKind| off.iter().any(|r| r.kind() == k);
    let (mask, paste) = (has(RuleKind::SolderMaskExpansion), has(RuleKind::PasteMaskExpansion));
    if off.is_empty() {
        return None;
    }
    let names = off.iter().map(|r| r.name()).collect::<Vec<_>>().join(", ");
    let rules = Expansions::of(b);
    // What item `i` takes, of the mask and the paste.
    let of = |i: &Item, part: Option<&Component>| -> Option<Expansion> {
        let k = i.origin.as_ref()?.index as usize;
        let (m, p) = match &i.kind {
            Kind::Pad(p) if matches!(p.layer, Layer::Copper(_) | Layer::MultiLayer) => d.pads().get(k)?.expansions(),
            Kind::Via(v) if !v.mask.open.is_none() => (d.vias().get(k)?.mask_expansion().0, 0),
            _ => return None,
        };
        let now = rules.of_item(i, part);
        let take = |off: bool, now: Option<_>, v: i32| (off && now.is_none()).then(|| nm(v));
        let e = Expansion { mask: take(mask, now.mask, m), paste: take(paste, now.paste, p).filter(|&p| p != 0), ..Default::default() };
        (!e.is_empty()).then_some(e)
    };
    let free: Vec<_> = b.items.iter().map(|i| of(i, None)).collect();
    let parts: Vec<Vec<_>> = b.components.iter().map(|c| c.footprint.items.iter().map(|i| of(i, Some(c))).collect()).collect();
    let mut n = 0;
    let mut set = |i: &mut Item, e: Expansion| {
        n += 1;
        match &mut i.kind {
            Kind::Pad(p) => (p.expansion.mask, p.expansion.paste) = (p.expansion.mask.or(e.mask), p.expansion.paste.or(e.paste)),
            Kind::Via(v) => v.mask.expansion = e.mask,
            _ => {}
        }
    };
    for (i, e) in free.into_iter().enumerate().filter_map(|(i, e)| Some((i, e?))) {
        set(&mut b.items[i], e);
    }
    for (c, i, e) in parts.into_iter().enumerate().flat_map(|(c, v)| v.into_iter().enumerate().filter_map(move |(i, e)| Some((c, i, e?)))) {
        set(&mut b.components[c].footprint.items[i], e);
    }
    (n > 0).then(|| format!("rules switched off in Altium ({names}) set the solder mask or paste of {n} pad(s) and via(s). Altium's fab files still use what it last worked out from them, so each now has that as its own expansion, and switching the rule on does not change it"))
}

fn records(d: &PcbDoc) -> &[ap::PropRecord] {
    match d.streams.get(OPENINGS) {
        Some(ap::Data::Props(r)) => &r.items,
        _ => &[],
    }
}

/// The primitive stream and index record `r` is about.
fn target(d: &PcbDoc, r: &ap::PropRecord) -> Option<(&'static str, u32)> {
    let of = r.get("PRIMITIVEOBJECTID")?;
    let index: u32 = r.get_i64("PRIMITIVEINDEX")?.try_into().ok()?;
    if of.eq_ignore_ascii_case("Region") {
        if (index as usize) < d.regions().len() {
            return Some(("Regions6", index));
        }
        return ((index as usize) < d.shape_regions().len()).then_some(("ShapeBasedRegions6", index));
    }
    let stream = ["Fills6", "Tracks6", "Arcs6"].into_iter().find(|s| crate::writeback::object_id(s).eq_ignore_ascii_case(&of))?;
    Some((stream, index))
}

/// The free copper tracks of `b`, just read from `d`, that the file has more to say of than a track
/// here holds: a solder mask or paste opening, being locked, or a union or polygon it is part of.
/// Not the union of a length tuning pattern: that is looked after with the pattern.
pub(crate) fn own_settings(d: &PcbDoc, b: &Board) -> Vec<OwnSettings> {
    let plain = |r: &ap::PropRecord| r.get("TYPE").as_deref() == Some("Mask") && MODES.iter().all(|m| r.get(m).is_none_or(|m| m.eq_ignore_ascii_case("None")));
    let set: BTreeSet<u32> = records(d).iter().filter(|r| !plain(r)).filter_map(|r| target(d, r)).filter(|t| t.0 == "Tracks6").map(|t| t.1).collect();
    let tuned: BTreeSet<u32> = d.smart_unions().iter().filter(|r| crate::tuning::lanes_of(r) > 0).filter_map(crate::tuning::union_of).collect();
    let own = |i: &Item| {
        let o = i.origin.as_ref().filter(|o| o.stream == "Tracks6")?;
        let t = d.tracks().get(o.index as usize)?;
        Some(set.contains(&o.index) || t.is_locked() || t.union().is_some_and(|u| !tuned.contains(&u)) || t.polygon().is_some())
    };
    b.items.iter().filter(|i| matches!(i.kind, Kind::Track { layer: Layer::Copper(_), .. }) && own(i) == Some(true)).map(|i| OwnSettings { id: i.id }).collect()
}

/// An opening to add: its part, origin index, net and shape.
type Bare = (Option<usize>, usize, Option<NetId>, Kind);

/// The solder mask and paste openings Altium makes over regions and fills, as areas on those
/// layers beside the copper: record `k` gives the mask's origin index `2k` and the paste's
/// `2k + 1`. Also what to say of those not read.
pub(crate) fn left_bare(d: &PcbDoc, b: &Board) -> (Vec<Bare>, Option<String>) {
    let mode = |r: &ap::PropRecord, k: usize| r.get(MODES[k]).filter(|m| !m.eq_ignore_ascii_case("None"));
    let open: Vec<_> = records(d).iter().enumerate().filter(|(_, r)| r.get("TYPE").as_deref() == Some("Mask") && (0..2).any(|k| mode(r, k).is_some()))
        // A keepout is not plotted, whatever its record says.
        .filter(|(_, r)| target(d, r).is_none_or(|(s, i)| !crate::keepout::flagged(d, s, i as usize))).collect();
    if open.is_empty() {
        return Default::default();
    }
    let parts = b.components.iter().enumerate().flat_map(|(c, p)| p.footprint.items.iter().map(move |i| (i, Some(c))));
    let at: BTreeMap<(&str, u32), (&Item, Option<usize>)> = b.items.iter().map(|i| (&**i, None)).chain(parts)
        .filter(|(i, _)| matches!(i.kind, Kind::Fill { .. } | Kind::Region { kind: RegionKind::Copper | RegionKind::Teardrop, .. }))
        .filter_map(|(i, c)| i.origin.as_ref().map(|o| ((o.stream.as_str(), o.index), (i, c)))).collect();
    let rules = Expansions::of(b);
    let last = d.copper_layers().len().max(2) as u8 - 1;
    let (mut out, mut lost) = (vec![], BTreeMap::<String, usize>::new());
    for (n, r) in open {
        let Some(&(item, comp)) = target(d, r).and_then(|t| at.get(&t)) else {
            *lost.entry(r.get("PRIMITIVEOBJECTID").unwrap_or_default().to_lowercase()).or_default() += 1;
            continue;
        };
        let (layer, shape) = match &item.kind {
            Kind::Region { layer, polygon, .. } => (*layer, polygon.clone()),
            Kind::Fill { layer, a, b, angle } => (*layer, Polygon::new(fill_ring(*a, *b, *angle))),
            _ => continue,
        };
        let layers = match layer {
            Layer::Copper(0) => [Layer::TopSolder, Layer::TopPaste],
            Layer::Copper(l) if l == last => [Layer::BottomSolder, Layer::BottomPaste],
            _ => continue,
        };
        let by_rule = rules.of_rules(item, comp.map(|c| &*b.components[c]));
        for (k, by_rule) in [by_rule.mask, by_rule.paste].into_iter().enumerate() {
            let Some(mode) = mode(r, k) else { continue };
            let own = || r.get(["SOLDERMASKEXPANSION_MANUAL", "PASTEMASKEXPANSION_MANUAL"][k]).and_then(|v| ap::units::parse_length(&v)).map(nm);
            let by: Coord = if mode.eq_ignore_ascii_case("Manual") { own() } else { by_rule }.unwrap_or(0);
            out.extend(coppercraft_pour::grown(&shape, by).into_iter().map(|polygon| (comp, 2 * n + k, item.net, Kind::Region { layer: layers[k], polygon, kind: RegionKind::Copper })));
        }
    }
    let what = lost.iter().map(|(k, n)| format!("{n} {k}(s)")).collect::<Vec<_>>().join(", ");
    (out, (!what.is_empty()).then(|| format!("Altium leaves copper bare of solder mask, or puts paste on it, over {what}, which is not imported: draw those openings on the solder mask or paste layer, or check those files against Altium")))
}

/// The primitive whose opening is `i` in [`OPENINGS`].
pub(crate) fn opens(d: &PcbDoc, i: usize) -> Option<(&'static str, usize)> {
    target(d, records(d).get(i / 2)?).map(|(s, k)| (s, k as usize))
}

/// Cover opening `i` with mask again, or leave its paste out.
pub(crate) fn close(d: &mut PcbDoc, i: usize) {
    if let Some(ap::Data::Props(r)) = d.streams.get_mut(OPENINGS) && let Some(r) = r.items.get_mut(i / 2) {
        r.set(MODES[i % 2], "None");
    }
}
