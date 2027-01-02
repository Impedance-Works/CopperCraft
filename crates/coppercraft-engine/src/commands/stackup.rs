//! What the fab builds: board thickness, copper weight, surface finish and colours.

use super::stack_moves::{Moves, by_count, by_names, carry, copper_rows};
use super::stackup_apply::{left_out, refusal};
use super::{Len, board_mut};
use crate::{Command, Error, Result, params};
use coppercraft_model::geom::{Coord, mm, to_mm};
use coppercraft_model::pcb::{self, Ply, StackKind};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_STACKUP]
}

pub const FINISHES: &[(&str, &[&str])] = &[
    ("HASL lead-free", &["hasl lead-free", "hasl lead free", "lead-free hasl", "lead free hasl", "lf-hasl", "lf hasl", "hasl-lf", "hasl lf", "hal lead-free"]),
    ("HASL", &["hasl", "hasl leaded", "leaded hasl", "hal", "hal snpb"]),
    ("ENIG", &["enig", "immersion gold"]),
    ("OSP", &["osp"]),
    ("Immersion silver", &["immersion silver", "silver"]),
    ("Immersion tin", &["immersion tin", "tin"]),
    ("ENEPIG", &["enepig"]),
    ("None", &["none", "bare"]),
];
pub const MASKS: &[&str] = &["Green", "Red", "Yellow", "Blue", "White", "Black", "Purple", "Matte black", "Matte green"];
pub const SILKS: &[&str] = &["White", "Black", "Yellow"];

fn pick(what: &str, v: &str, list: &[&str]) -> Result<String> {
    let k = v.trim().replace(['_', '-'], " ").to_ascii_lowercase();
    list.iter()
        .find(|x| x.to_ascii_lowercase() == k)
        .map(|x| x.to_string())
        .ok_or_else(|| Error::Refused(format!("unknown {what} colour `{v}`: use one of {}", list.join(", "))))
}

fn finish(v: &str) -> Result<String> {
    let k = v.trim().replace('_', " ").to_ascii_lowercase();
    FINISHES
        .iter()
        .find(|(name, alias)| name.to_ascii_lowercase() == k || alias.contains(&k.as_str()))
        .map(|(name, _)| name.to_string())
        .ok_or_else(|| Error::Refused(format!("unknown finish `{v}`: use one of {}", FINISHES.iter().map(|f| f.0).collect::<Vec<_>>().join(", "))))
}

/// "1oz", "0.5 oz", "35um", "0.035mm" or nanometres, always more than zero.
pub(super) fn copper(v: &Value) -> Result<Coord> {
    let bad = || Error::Refused(format!("copper weight `{v}` must be more than zero: write it like \"1oz\" or \"35um\""));
    let t = if let Some(s) = v.as_str()
        && let Some(n) = s.trim().to_ascii_lowercase().strip_suffix("oz")
    {
        let oz: f64 = n.trim().parse().map_err(|_| bad())?;
        if !oz.is_finite() || oz <= 0.0 {
            return Err(bad());
        }
        (oz * 35_000.0).round() as Coord
    } else {
        serde_json::from_value::<Len>(v.clone()).map(|l| l.0).map_err(|_| bad())?
    };
    if t <= 0 {
        return Err(bad());
    }
    Ok(t)
}

fn oz(t: Coord) -> String {
    let oz = t as f64 / 35_000.0;
    if (oz * 2.0 - (oz * 2.0).round()).abs() < 0.02 { format!("{}oz", (oz * 2.0).round() / 2.0) } else { format!("{:.0}um", t as f64 / 1000.0) }
}

/// The stackup as JSON, for the command result and the fab notes.
pub fn describe(b: &pcb::Board) -> Value {
    let fab = b.fab.clone().unwrap_or_default();
    let cu: Vec<&pcb::StackLayer> = b.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).collect();
    let outer = cu.first().map(|l| l.thickness).unwrap_or(35_000);
    let inner = cu.get(1..cu.len().saturating_sub(1)).and_then(|s| s.first()).map(|l| l.thickness);
    json!({
        "thickness_mm": (to_mm(b.thickness()) * 1000.0).round() / 1000.0,
        "copper_layers": cu.len(),
        "outer_copper": oz(outer),
        "inner_copper": inner.map(oz),
        "finish": fab.finish,
        "mask": fab.mask,
        "silk": fab.silk,
        "stackup": b.stackup,
        "layers": b.stack.layers.iter().map(|l| json!({"name": l.name, "kind": l.kind, "thickness_mm": to_mm(l.thickness), "material": l.material})).collect::<Vec<_>>(),
    })
}

/// One copper layer asked for in `layers`: a name (a signal layer) or `{name, kind}`.
#[derive(Deserialize)]
#[serde(untagged)]
enum CuArg {
    Name(String),
    Full { name: String, #[serde(default)] kind: Option<String> },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LayersArg {
    Count(usize),
    List(Vec<CuArg>),
}

/// Move a library footprint's copper to the layers of the board it goes onto. A library counts
/// its own copper from the top (at least two layers), so its highest one is its bottom: that goes
/// to the board's bottom. An inner layer stays where it is, and is refused when the board has no
/// such inner layer. Every way a library footprint reaches a board goes through here, and so does
/// the comparison that says a placed one differs from the library.
pub(super) fn onto_board(fp: &mut pcb::Footprint, b: &pcb::Board) -> Result<()> {
    let m = b.stack.copper_count().max(2) as u8;
    let mut used = vec![];
    for it in &fp.items {
        used.extend(it.kind.layers().into_iter().flatten().filter_map(|l| if let pcb::Layer::Copper(i) = l { Some(i) } else { None }));
    }
    let bottom = used.iter().copied().max().unwrap_or(1).max(1);
    if let Some(i) = used.iter().find(|&&i| i != 0 && i != bottom && i + 1 >= m) {
        return Err(Error::Refused(format!("footprint {} has copper on its inner layer {i}, which this {m}-layer board does not have: give the board more layers with pcb.stackup, or choose another footprint", fp.name)));
    }
    if bottom + 1 != m {
        for it in &mut fp.items {
            for l in it.kind.layers_mut() {
                if *l == pcb::Layer::Copper(bottom) {
                    *l = pcb::Layer::Copper(m - 1);
                }
            }
        }
    }
    Ok(())
}

/// The copper of `b` for a stack of `m` layers: a layer that stays keeps its name and kind, and new
/// ones, signal layers with free names, go in above the bottom.
pub(super) fn counted(b: &pcb::Board, m: usize) -> Vec<(String, StackKind)> {
    let old: Vec<(String, StackKind)> = copper_rows(&b.stack).into_iter().map(|l| (l.name.clone(), l.kind)).collect();
    let mut out: Vec<(String, StackKind)> = vec![];
    for (i, from) in by_count(old.len().max(2), m).into_iter().enumerate() {
        let kept = from.and_then(|p| old.get(p));
        let free = |n: &String| !old.iter().chain(&out).any(|o| o.0.eq_ignore_ascii_case(n));
        let name = || if i == 0 { "Top Layer".into() } else if i + 1 == m { "Bottom Layer".into() } else { (i..).map(|k| format!("Mid-Layer {k}")).find(free).unwrap_or_default() };
        let row = kept.cloned().unwrap_or_else(|| (name(), StackKind::Signal));
        out.push(row);
    }
    out
}

/// Rebuild the copper layers (top to bottom) with FR-4 between them, keeping the finished
/// thickness and the outer copper weight. The copper goes with its layer: the old bottom's to the new
/// bottom, an inner layer's to where its name now is. Copper on an inner layer the new stack drops is
/// refused.
fn set_layers(b: &mut pcb::Board, arg: LayersArg) -> Result<()> {
    let named = matches!(arg, LayersArg::List(_));
    let m = match &arg {
        LayersArg::Count(m) => *m,
        LayersArg::List(v) => v.len(),
    };
    if !(2..=32).contains(&m) || m % 2 == 1 {
        return Err(Error::Refused(format!("{m} copper layers: give an even count from 2 to 32 (fabs build 2, 4, 6...), top to bottom")));
    }
    let list: Vec<(String, StackKind)> = match arg {
        LayersArg::Count(m) => counted(b, m),
        LayersArg::List(v) => v
            .into_iter()
            .map(|c| match c {
                CuArg::Name(n) => Ok((n.trim().to_string(), StackKind::Signal)),
                CuArg::Full { name, kind } => {
                    let name = name.trim().to_string();
                    match kind.as_deref().map(|k| k.to_ascii_lowercase()) {
                        None => Ok((name, StackKind::Signal)),
                        Some(k) if k == "signal" || k == "sig" => Ok((name, StackKind::Signal)),
                        Some(k) if k == "plane" => Ok((name, StackKind::Plane)),
                        Some(k) => Err(Error::Refused(format!("layer `{name}` has kind `{k}`: use \"signal\" or \"plane\""))),
                    }
                }
            })
            .collect::<Result<_>>()?,
    };
    if let Some((n, _)) = list.iter().find(|(n, _)| n.trim().is_empty()) {
        return Err(Error::Refused(format!("a copper layer has an empty name `{n}`: name every layer")));
    }
    let mut seen = std::collections::HashSet::new();
    for (n, _) in &list {
        if !seen.insert(n.to_ascii_lowercase()) {
            return Err(Error::Refused(format!("two copper layers are called `{n}`: give each layer a name of its own")));
        }
    }
    for (k, (n, kind)) in list.iter().enumerate() {
        if *kind == StackKind::Plane && (k == 0 || k + 1 == m) {
            return Err(Error::Refused(format!("`{n}` is an outer layer and parts sit on it: only inner layers can be planes")));
        }
    }
    // Which old layer each one is. An imported plane keeps its own number, with its copper on it.
    let from = if named { by_names(&b.stack, &list.iter().map(|l| l.0.as_str()).collect::<Vec<_>>()) } else { by_count(b.stack.copper_count().max(2), m) };
    let was: Vec<Option<pcb::StackLayer>> = from.iter().map(|f| f.and_then(|p| copper_rows(&b.stack).get(p).copied().cloned())).collect();
    let label = |k: usize| was[k].as_ref().and_then(|l| l.layer).filter(|l| matches!(l, pcb::Layer::Plane(_))).unwrap_or(pcb::Layer::Copper(k as u8));
    let moves = Moves::new(b, &from, (0..m).map(label).collect());
    carry(b, &moves, |b, blocked| if named { left_out(b, blocked) } else { refusal(b, m, blocked) })?;
    let planes: Vec<bool> = list.iter().map(|l| l.1 == StackKind::Plane).collect();
    let total = b.thickness();
    let old_cu: Vec<&pcb::StackLayer> = b.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).collect();
    let outer = old_cu.first().map(|l| l.thickness).unwrap_or(35_000);
    let inner = old_cu.get(1).filter(|_| old_cu.len() > 2).map(|l| l.thickness).unwrap_or(35_000);
    let cu_sum = outer * 2 + inner * (m as Coord - 2);
    let masks = b.stack.layers.iter().any(|l| l.kind == StackKind::SolderMask);
    let other: Coord = b.stack.layers.iter().filter(|l| !matches!(l.kind, StackKind::Signal | StackKind::Plane | StackKind::Dielectric)).map(|l| l.thickness).sum::<Coord>() + if masks { 0 } else { 20_000 };
    let diel = total - cu_sum - other;
    if diel < mm(0.05) * (m as Coord - 1) {
        return Err(Error::Refused(format!("{:.2} mm is too thin for {m} copper layers; make the board thicker first", to_mm(total))));
    }
    let gaps = m as Coord - 1;
    // Outer prepregs 0.2 mm (a typical 7628 ply, so outer-layer 50 ohm tracks come out near
    // 0.35 mm), the rest shared by the inner dielectrics; an even split when that leaves them thin.
    let pp = mm(0.2);
    let thick: Vec<Coord> = if m >= 4 && diel - 2 * pp >= mm(0.1) * (gaps - 2) {
        let inner = gaps - 2;
        let rest = diel - 2 * pp;
        (1..m).map(|k| if k == 1 || k == m - 1 { pp } else if k == m - 2 { rest - rest / inner * (inner - 1) } else { rest / inner }).collect()
    } else {
        (1..m).map(|k| if k == m - 1 { diel - diel / gaps * (gaps - 1) } else { diel / gaps }).collect()
    };
    // Older boards call the prepregs Core and the cores Prepreg. One that does keeps its names while its layer count stays.
    let swapped = m > 2 && b.stack.layers.iter().filter(|l| l.kind == StackKind::Dielectric).map(|l| l.name.clone()).eq((1..m).map(|k| format!("{} {}", if k % 2 == 1 { "Core" } else { "Prepreg" }, k.div_ceil(2))));
    let mut layers = vec![];
    for (k, (name, kind)) in list.into_iter().enumerate() {
        if k > 0 {
            let t = thick[k - 1];
            // Prepreg on the outside and between cores, a core in the middle, as fabs press them.
            let core = m == 2 || k % 2 == 0;
            let (mat, dk) = if core { ("FR-4 core", 4.6) } else { ("FR-4 prepreg", 4.4) };
            let n = if m == 2 { "Core".into() } else if core != swapped { format!("Core {}", k.div_ceil(2)) } else { format!("Prepreg {}", k.div_ceil(2)) };
            layers.push(pcb::StackLayer { layer: None, name: n, kind: StackKind::Dielectric, thickness: t, material: mat.into(), dielectric_constant: Some(dk), ply: Ply::of(mat), altium: None });
        }
        let t = if k == 0 || k + 1 == m { outer } else { inner };
        let (kind, altium) = was[k].as_ref().map_or((kind, None), |l| (l.kind, l.altium));
        layers.push(pcb::StackLayer { layer: Some(label(k)), name, kind, thickness: t, material: "Copper".into(), dielectric_constant: None, ply: None, altium });
    }
    // Keep any non-copper, non-dielectric entries (mask, overlay, paste) at the outside.
    let top: Vec<pcb::StackLayer> = b.stack.layers.iter().take_while(|l| !matches!(l.kind, StackKind::Signal | StackKind::Plane | StackKind::Dielectric)).cloned().collect();
    let bottom: Vec<pcb::StackLayer> = b.stack.layers.iter().rev().take_while(|l| !matches!(l.kind, StackKind::Signal | StackKind::Plane | StackKind::Dielectric)).cloned().collect::<Vec<_>>().into_iter().rev().collect();
    b.stack.layers = top.into_iter().chain(layers).chain(bottom).collect();
    // A layer that becomes a signal layer, or a plane, takes its copper along.
    for (k, plane) in planes.into_iter().enumerate() {
        coppercraft_model::copper::set_plane(b, k, plane);
    }
    b.stackup = None;
    Ok(())
}

cmd!(PCB_STACKUP, "pcb.stackup", "Layer Stack", "Set what the fab builds: `layers`, the copper layers top to bottom (a count like 4, or distinct names such as [\"Top Layer\", {\"name\": \"GND\", \"kind\": \"plane\"}, {\"name\": \"PWR\", \"kind\": \"plane\"}, \"Bottom Layer\"]; copper on the old bottom layer moves to the new one, and an inner layer's copper goes where its name goes: a new name renames the layer in that place, and an inner layer left out must be empty), finished `thickness` (\"1.6mm\"), `copper` weight of the outer layers (\"1oz\", \"2oz\", \"35um\") and of `inner_copper`, surface `finish` (HASL, HASL lead-free, ENIG, OSP...), solder `mask` and `silk` colours. With only `board` it returns the current stackup. `preset` puts a published stackup on the board (\"JLC04161H-7628\"), as pcb.stackup.apply does, before the other settings. It goes into the Gerber job file and the fab readme.", edits: true,
    example: json!({"board": 0, "thickness": "1.6mm", "copper": "1oz", "finish": "ENIG", "mask": "green", "silk": "white"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, preset: Option<String>, layers: Option<LayersArg>, thickness: Option<Len>, copper: Option<Value>, inner_copper: Option<Value>, finish: Option<String>, mask: Option<String>, silk: Option<String> }
        let a: A = params("pcb.stackup", v)?;
        let b = board_mut(s, a.board)?;
        let mut changes = None;
        if let Some(p) = &a.preset {
            if a.layers.is_some() {
                return Err(Error::Refused("a preset sets the copper layers itself: give `preset` or `layers`, not both".into()));
            }
            changes = Some(super::stackup_apply::apply(b, super::stackup_apply::find(p)?)?.changes);
        }
        if let Some(l) = a.layers {
            set_layers(b, l)?;
        }
        let set = b.stack.clone();
        let n = b.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).count();
        if a.copper.is_some() || a.inner_copper.is_some() || a.thickness.is_some() {
            let outer = a.copper.as_ref().map(copper).transpose()?;
            let inner = a.inner_copper.as_ref().map(copper).transpose()?;
            if inner.is_some() && n <= 2 {
                return Err(Error::Refused(format!("the board has {n} copper layers and no inner ones; leave inner_copper out")));
            }
            let old = b.thickness();
            for (k, l) in b.stack.layers.iter_mut().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).enumerate() {
                let w = if k == 0 || k == n - 1 { outer } else { inner };
                if let Some(w) = w {
                    if !(mm(0.005)..=mm(0.21)).contains(&w) {
                        return Err(Error::Refused(format!("copper {:.0} um is outside 5 to 210 um (0.5oz is 17.5 um, 1oz 35 um, 2oz 70 um)", w as f64 / 1000.0)));
                    }
                    l.thickness = w;
                }
            }
            // Keep the finished thickness (the asked one, or the old one) by resizing the dielectrics.
            let want = a.thickness.map(|t| t.0).unwrap_or(old);
            if !(mm(0.2)..=mm(3.2)).contains(&want) {
                return Err(Error::Refused(format!("board thickness {:.2} mm is outside 0.2 to 3.2 mm (1.6 mm is standard)", to_mm(want))));
            }
            let diel: Coord = b.stack.layers.iter().filter(|l| l.kind == StackKind::Dielectric).map(|l| l.thickness).sum();
            let rest = b.thickness() - diel;
            let target = want - rest;
            if diel <= 0 || target < mm(0.05) {
                return Err(Error::Refused(format!("{:.2} mm is too thin for this copper; choose a thicker board or lighter copper", to_mm(want))));
            }
            let mut left = target;
            let count = b.stack.layers.iter().filter(|l| l.kind == StackKind::Dielectric).count();
            for (i, l) in b.stack.layers.iter_mut().filter(|l| l.kind == StackKind::Dielectric).enumerate() {
                let t = if i + 1 == count { left } else { (l.thickness as i128 * target as i128 / diel as i128) as Coord };
                l.thickness = t;
                left -= t;
            }
        }
        if a.finish.is_some() || a.mask.is_some() || a.silk.is_some() {
            let mut f = b.fab.clone().unwrap_or_default();
            if let Some(x) = &a.finish { f.finish = finish(x)? }
            if let Some(x) = &a.mask { f.mask = pick("mask", x, MASKS)? }
            if let Some(x) = &a.silk { f.silk = pick("silk", x, SILKS)? }
            b.fab = Some(f);
        }
        if b.stack != set && let Some(c) = b.stackup.as_mut() {
            c.changed = true;
        }
        let mut r = describe(b);
        if let (Some(changes), Some(c)) = (changes, &b.stackup) {
            r["preset"] = json!(c.name);
            r["changes"] = json!(changes.into_iter().map(|c| c.1).collect::<Vec<_>>());
        }
        Ok(r)
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::pcb::{Ply, StackKind};
    use serde_json::json;

    #[test]
    fn stackup_sets_thickness_copper_finish_and_colours() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let r = s.run("pcb.stackup", json!({"board": 0})).unwrap();
        assert_eq!((r["thickness_mm"].as_f64(), r["outer_copper"].as_str(), r["finish"].as_str()), (Some(1.6), Some("1oz"), Some("HASL lead-free")));
        let r = s.run("pcb.stackup", json!({"board": 0, "thickness": "1mm", "copper": "2oz", "finish": "enig", "mask": "matte_black", "silk": "WHITE"})).unwrap();
        assert_eq!((r["thickness_mm"].as_f64(), r["outer_copper"].as_str(), r["finish"].as_str(), r["mask"].as_str()), (Some(1.0), Some("2oz"), Some("ENIG"), Some("Matte black")));
        let e = s.run("pcb.stackup", json!({"board": 0, "finish": "chocolate"})).unwrap_err().to_string();
        assert!(e.contains("ENIG") && e.contains("chocolate"), "{e}");
        assert!(s.run("pcb.stackup", json!({"board": 0, "inner_copper": "1oz"})).is_err());
        assert!(s.run("pcb.stackup", json!({"board": 0, "thickness": "0.1mm"})).is_err());
        // A refused change leaves the board as it was.
        assert_eq!(s.run("pcb.stackup", json!({"board": 0})).unwrap()["thickness_mm"].as_f64(), Some(1.0));
    }

    #[test]
    fn changing_copper_weight_alone_keeps_the_finished_thickness() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let before = dielectrics(&s);
        let r = s.run("pcb.stackup", json!({"board": 0, "copper": "2oz"})).unwrap();
        assert_eq!((r["thickness_mm"].as_f64(), r["outer_copper"].as_str()), (Some(1.6), Some("2oz")), "{r}");
        let after = dielectrics(&s);
        assert!(after[0].0 < before[0].0, "the dielectric takes up the thicker copper: {before:?} to {after:?}");
    }

    #[test]
    fn stackup_layers_make_a_four_layer_board_and_move_the_bottom_copper() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 1, "width": "0.2mm", "points": [["1mm", "1mm"], ["5mm", "1mm"]]})).unwrap();
        let r = s.run("pcb.stackup", json!({"board": 0, "layers": ["Top Layer", {"name": "GND", "kind": "plane"}, {"name": "PWR", "kind": "plane"}, "Bottom Layer"]})).unwrap();
        assert_eq!((r["copper_layers"].as_u64(), r["thickness_mm"].as_f64()), (Some(4), Some(1.6)), "{r}");
        let kinds: Vec<String> = r["layers"].as_array().unwrap().iter().map(|l| l["kind"].as_str().unwrap().to_string()).collect();
        assert_eq!(kinds, ["signal", "dielectric", "plane", "dielectric", "plane", "dielectric", "signal"]);
        let b = &s.project.boards[0];
        assert!(b.items.iter().any(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Track { layer: coppercraft_model::pcb::Layer::Copper(3), .. })));
        // Planes on the outside, odd counts and dropping used inner layers are refused.
        assert!(s.run("pcb.stackup", json!({"board": 0, "layers": [{"name": "G", "kind": "plane"}, "B"]})).is_err());
        assert!(s.run("pcb.stackup", json!({"board": 0, "layers": 3})).is_err());
        s.run("pcb.stackup.layer", json!({"board": 0, "layer": "GND", "kind": "signal"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 1, "width": "0.2mm", "points": [["1mm", "3mm"], ["5mm", "3mm"]]})).unwrap();
        let e = s.run("pcb.stackup", json!({"board": 0, "layers": 2})).unwrap_err().to_string();
        assert!(e.contains("GND"), "{e}");
        assert_eq!(s.project.boards[0].stack.copper_count(), 4);
        s.run("pcb.stackup", json!({"board": 0, "layers": 6})).unwrap();
        assert!(s.project.boards[0].items.iter().any(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Track { layer: coppercraft_model::pcb::Layer::Copper(5), .. })));
    }

    #[test]
    fn impedance_layer_overrides_follow_the_stack() {
        use coppercraft_model::pcb::Layer::Copper;
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50, "layer": "bottom", "top_ref": "Mid-Layer 1"})).unwrap();
        s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "layer": "top", "bottom_ref": "bottom"})).unwrap();
        s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "layer": "Mid-Layer 2", "off": true})).unwrap();
        let layers = |s: &Session| s.project.boards[0].impedance[0].layers.iter().map(|l| (l.layer, l.off, l.top_ref, l.bottom_ref)).collect::<Vec<_>>();
        s.run("pcb.stackup", json!({"board": 0, "layers": 6})).unwrap();
        let l = layers(&s);
        assert_eq!((l[0].0, l[0].2), (Copper(5), Some(Copper(1))), "{l:?}");
        assert_eq!((l[1].0, l[1].3), (Copper(0), Some(Copper(5))), "{l:?}");
        assert_eq!((l[2].0, l[2].1), (Copper(2), true), "{l:?}");
        // On 2 layers the inner ones are gone: a setting for one goes, and so does one that used one.
        s.run("pcb.stackup", json!({"board": 0, "layers": 2})).unwrap();
        let l = layers(&s);
        assert_eq!(l.len(), 1, "{l:?}");
        assert_eq!((l[0].0, l[0].3), (Copper(0), Some(Copper(1))), "{l:?}");
    }

    /// A board with a GND pour on `layer`, shelved.
    fn shelved_pour(layers: usize, layer: u8) -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["20mm", "20mm"]})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": layers})).unwrap();
        s.run("pcb.pour.add", json!({"net": "GND", "layer": layer, "points": [[0, 0], ["10mm", 0], ["10mm", "10mm"]], "settings": {"remove_islands": false}})).unwrap();
        s.run("pcb.tools.polygon_pours.shelve_all_polygons", json!({})).unwrap();
        s
    }

    #[test]
    fn a_shelved_bottom_pour_stays_on_the_bottom() {
        let mut s = shelved_pour(2, 1);
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        s.run("pcb.tools.polygon_pours.restore_all_polygons", json!({})).unwrap();
        let layers: Vec<_> = s.project.boards[0].items.iter().filter_map(|i| if let coppercraft_model::pcb::Kind::Pour(p) = &i.kind { Some(p.layer) } else { None }).collect();
        assert_eq!(layers, [coppercraft_model::pcb::Layer::Copper(3)]);
    }

    #[test]
    fn a_layer_used_by_a_shelved_pour_is_not_dropped() {
        let mut s = shelved_pour(4, 2);
        let e = s.run("pcb.stackup", json!({"board": 0, "layers": 2})).unwrap_err().to_string();
        assert!(e.contains("Mid-Layer 2 has Polygon 1") && e.contains("Unshelve"), "{e}");
        assert_eq!(s.project.boards[0].stack.copper_count(), 4);
    }

    #[test]
    fn growing_or_shrinking_the_stack_keeps_the_names_and_kinds_of_the_layers_that_stay() {
        use coppercraft_model::pcb::StackKind::{Plane, Signal};
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let copper = |s: &Session| s.project.boards[0].stack.layers.iter().filter(|l| matches!(l.kind, Plane | Signal)).map(|l| (l.name.clone(), l.kind)).collect::<Vec<_>>();
        let named = |v: &[(&str, coppercraft_model::pcb::StackKind)]| v.iter().map(|(n, k)| (n.to_string(), *k)).collect::<Vec<_>>();
        let four = json!({"board": 0, "layers": ["Comp", {"name": "GND", "kind": "plane"}, {"name": "PWR", "kind": "plane"}, "Solder"]});
        for grow in [json!({"board": 0, "layers": 6}), json!({"board": 0, "preset": "JLC06161H-2116"})] {
            s.run("pcb.stackup", four.clone()).unwrap();
            s.run("pcb.stackup", grow).unwrap();
            assert_eq!(copper(&s), named(&[("Comp", Signal), ("GND", Plane), ("PWR", Plane), ("Mid-Layer 3", Signal), ("Mid-Layer 4", Signal), ("Solder", Signal)]));
            s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
            assert_eq!(copper(&s), named(&[("Comp", Signal), ("GND", Plane), ("PWR", Plane), ("Solder", Signal)]));
        }
        // A new layer never takes a name the board already uses.
        s.run("pcb.stackup", json!({"board": 0, "layers": ["Top Layer", "Mid-Layer 3", "PWR", "Bottom Layer"]})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": 6})).unwrap();
        let names: std::collections::HashSet<_> = copper(&s).into_iter().map(|c| c.0).collect();
        assert_eq!(names.len(), 6, "{names:?}");
    }

    #[test]
    fn solder_mask_counts_on_a_stack_that_lists_no_mask_rows() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        for stack in [json!({"board": 0, "layers": 4}), json!({"board": 0, "preset": "JLC04161H-7628"})] {
            s.run("pcb.stackup", stack).unwrap();
            let mut width = |mask: bool| s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50, "solder_mask": mask})).unwrap()["layers"][0]["width"].as_i64().unwrap();
            let (bare, covered) = (width(false), width(true));
            assert!(covered < bare, "{covered} covered, {bare} bare");
        }
    }

    fn dielectrics(s: &Session) -> Vec<(i64, f64)> {
        s.project.boards[0].stack.layers.iter().filter(|l| l.kind == coppercraft_model::pcb::StackKind::Dielectric).map(|l| (l.thickness, l.dielectric_constant.unwrap())).collect()
    }

    fn dielectric_names(s: &Session) -> Vec<&str> {
        s.project.boards[0].stack.layers.iter().filter(|l| l.kind == StackKind::Dielectric).map(|l| l.name.as_str()).collect()
    }

    #[test]
    fn dielectrics_are_named_by_what_they_are_and_an_older_board_keeps_its_names() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": 6})).unwrap();
        assert_eq!(dielectric_names(&s), ["Prepreg 1", "Core 1", "Prepreg 2", "Core 2", "Prepreg 3"]);
        for l in s.project.boards[0].stack.layers.iter().filter(|l| l.kind == StackKind::Dielectric) {
            assert!(l.name.starts_with(if l.ply == Some(Ply::Core) { "Core" } else { "Prepreg" }), "{l:?}");
        }
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        let old = ["Core 1", "Prepreg 1", "Core 2"];
        for (l, n) in s.project.boards[0].stack.layers.iter_mut().filter(|l| l.kind == StackKind::Dielectric).zip(old) {
            l.name = n.into();
        }
        s.run("pcb.stackup", json!({"board": 0, "layers": 4, "thickness": "1.2mm"})).unwrap();
        assert_eq!(dielectric_names(&s), old);
    }

    #[test]
    fn a_default_four_layer_stack_is_thin_prepreg_outside_a_core() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let r = s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        assert_eq!(r["thickness_mm"].as_f64(), Some(1.6), "{r}");
        let d = dielectrics(&s);
        assert_eq!((d[0], d[2]), ((200_000, 4.4), (200_000, 4.4)), "{d:?}");
        assert_eq!(dielectric_names(&s), ["Prepreg 1", "Core 1", "Prepreg 2"]);
        assert!(d[1].0 > 1_000_000 && d[1].1 == 4.6, "{d:?}");
        // So a 50 ohm outer track is a realistic width, not a millimetre.
        let r = s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
        let w = r["layers"][0]["width"].as_i64().unwrap();
        assert!((300_000..400_000).contains(&w), "{r}");
    }

    #[test]
    fn presets_put_the_fabs_published_stackup_on_the_board() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 1, "width": "0.2mm", "points": [["1mm", "1mm"], ["5mm", "1mm"]]})).unwrap();
        let r = s.run("pcb.stackup", json!({"board": 0, "preset": "jlc04161h 7628"})).unwrap();
        assert_eq!((r["preset"].as_str(), r["copper_layers"].as_u64(), r["outer_copper"].as_str()), (Some("JLC04161H-7628"), Some(4), Some("1oz")), "{r}");
        assert_eq!(dielectrics(&s), [(210_400, 4.4), (1_065_000, 4.6), (210_400, 4.4)]);
        // The old bottom copper moved to the new bottom layer.
        assert!(s.project.boards[0].items.iter().any(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Track { layer: coppercraft_model::pcb::Layer::Copper(3), .. })));
        // Layer names stay; a 6-layer preset grows the stack.
        s.run("pcb.stackup", json!({"board": 0, "layers": ["Top Layer", {"name": "GND", "kind": "plane"}, {"name": "PWR", "kind": "plane"}, "Bottom Layer"]})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "preset": "JLC04161H-3313"})).unwrap();
        assert!(s.project.boards[0].stack.layers.iter().any(|l| l.name == "GND" && l.kind == coppercraft_model::pcb::StackKind::Plane));
        assert_eq!(dielectrics(&s)[0], (99_400, 4.1));
        let r = s.run("pcb.stackup", json!({"board": 0, "preset": "JLC06"})).unwrap();
        assert_eq!(r["copper_layers"].as_u64(), Some(6), "{r}");
        assert_eq!(dielectrics(&s).len(), 7, "two plies of different glass in each outer prepreg");
        // Ambiguous or unknown names, and preset with layers, are refused with the list.
        let e = s.run("pcb.stackup", json!({"board": 0, "preset": "JLC04"})).unwrap_err().to_string();
        assert!(e.contains("more than one") && e.contains("JLC04161H-3313"), "{e}");
        assert!(s.run("pcb.stackup", json!({"board": 0, "preset": "acme"})).unwrap_err().to_string().contains("JLC04161H-7628"));
        assert!(s.run("pcb.stackup", json!({"board": 0, "preset": "JLC06", "layers": 4})).is_err());
    }
    #[test]
    fn a_huge_layer_count_is_refused_before_making_the_layers() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let e = s.run("pcb.stackup", json!({"board": 0, "layers": usize::MAX})).unwrap_err().to_string();
        assert!(e.contains("even count from 2 to 32"), "{e}");
        assert_eq!(s.project.boards[0].stack.copper_count(), 2);
    }

    #[test]
    fn copper_layers_need_distinct_names() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        for layers in [json!(["Top", "GND", "GND", "Bottom"]), json!(["Top", "GND", " gnd ", "Bottom"])] {
            let e = s.run("pcb.stackup", json!({"board": 0, "layers": layers})).unwrap_err().to_string();
            assert!(e.contains("two copper layers are called"), "{e}");
            assert_eq!(s.project.boards[0].stack.copper_count(), 2);
        }
    }
}
