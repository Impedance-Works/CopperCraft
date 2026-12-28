//! Layer Stack Manager > Impedance: named impedance profiles, each solved to a track width (and
//! a gap for a pair) on every signal layer from the stack ([`coppercraft_model::impedance`]).

use super::board::{LayerArg, layer};
use super::{Len, board_mut};
use crate::{Command, Error, Session, params};
use coppercraft_model::impedance::{self as imp, ImpedanceProfile, ProfileLayer, Source};
use coppercraft_model::pcb::{self, StackKind};
use coppercraft_model::rules::Rule;
use coppercraft_model::{Project, Shared};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_IMPEDANCE, &PCB_IMPEDANCE_PROFILE, &PCB_IMPEDANCE_DELETE]
}

fn board(s: &Session, i: usize) -> crate::Result<&pcb::Board> {
    s.project.boards.get(i).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {i} (the project has {})", s.project.boards.len())))
}

/// The profile called `name` (any case), or a refusal listing the board's profiles.
fn find(b: &pcb::Board, name: &str) -> crate::Result<usize> {
    b.impedance.iter().position(|p| p.name.eq_ignore_ascii_case(name.trim())).ok_or_else(|| {
        let names: Vec<&str> = b.impedance.iter().map(|p| p.name.as_str()).collect();
        Error::Refused(if names.is_empty() {
            "the board has no impedance profiles (make one with pcb.impedance.profile)".into()
        } else {
            format!("no impedance profile \"{name}\" (the board has {})", names.join(", "))
        })
    })
}

/// A copper layer of the stack, by stack name ("GND") or by the usual layer names and numbers.
fn copper(b: &pcb::Board, arg: &LayerArg) -> crate::Result<pcb::Layer> {
    if let LayerArg::S(s) = arg
        && let Some(l) = b.stack.layers.iter().find(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane) && l.name.eq_ignore_ascii_case(s.trim())).and_then(|l| l.layer)
    {
        return Ok(l);
    }
    let l = layer(b, arg)?;
    if !b.stack.layers.iter().any(|x| x.layer == Some(l) && matches!(x.kind, StackKind::Signal | StackKind::Plane)) {
        return Err(Error::Refused(format!("{} is not a copper layer of the stack (pcb.stackup lists them)", l.word())));
    }
    Ok(l)
}

/// A reference: a copper layer, or "none" for no plane on that side.
fn reference(b: &pcb::Board, arg: &LayerArg) -> crate::Result<Option<pcb::Layer>> {
    match arg {
        LayerArg::S(s) if s.trim().eq_ignore_ascii_case("none") || s.trim().is_empty() => Ok(None),
        _ => copper(b, arg).map(Some),
    }
}

fn target(v: &Value) -> crate::Result<f64> {
    let z = match v {
        Value::Number(n) => n.as_f64().filter(|z| *z > 0.0),
        Value::String(s) => imp::parse_target(s),
        _ => None,
    };
    z.filter(|z| (5.0..=500.0).contains(z)).ok_or_else(|| Error::Refused(format!("target {v} is not an impedance between 5 and 500 ohm (write 50 or \"90R\")")))
}

/// A profile and its solution on every layer, as JSON.
pub(crate) fn report(stack: &pcb::LayerStack, p: &ImpedanceProfile) -> Value {
    let layers: Vec<Value> = imp::solve(stack, p)
        .into_iter()
        .map(|r| match r {
            Ok(x) => {
                let names: Vec<&str> = stack.layers.iter().filter(|l| l.layer.is_some() && (l.layer == x.top_ref || l.layer == x.bottom_ref)).map(|l| l.name.as_str()).collect();
                let mut v = serde_json::to_value(&x).unwrap_or_default();
                v["references"] = json!(names);
                v
            }
            Err(e) => serde_json::to_value(e).unwrap_or_default(),
        })
        .collect();
    json!({"name": p.name, "differential": p.differential, "target": p.target, "gap": p.gap, "gap_ratio": p.gap_ratio, "solder_mask": p.solder_mask, "layers": layers})
}

/// After an edit, say which rules from Altium no longer ask for the sizes Altium worked out, or do
/// again: the stack, the profile or the rule changed. A rule from before [`imp::BASIS`] was kept
/// gets it from the board as it was.
pub(super) fn after_edit(before: &Project, after: &mut Project, result: &mut Value) {
    let mut said = vec![];
    for b in &mut after.boards {
        let Some(old) = before.boards.iter().find(|o| o.id == b.id).filter(|o| !Shared::same(o, b)) else { continue };
        if (&b.stack, &b.impedance, &b.rules) == (&old.stack, &old.impedance, &old.rules) {
            continue;
        }
        // Rules copied in Altium share one unique id, so the name goes first. A renamed rule is the
        // one of its id whose name is gone.
        let named = |o: &Rule, r: &Rule| o.kind() == r.kind() && o.unique_id() == r.unique_id() && o.name() == r.name();
        let renamed = |o: &Rule, r: &Rule| !r.unique_id().is_empty() && o.kind() == r.kind() && o.unique_id() == r.unique_id() && !b.rules.iter().any(|x| named(o, x));
        let was: Vec<Option<&Rule>> = b.rules.iter().map(|r| {
            r.get("IMPEDANCEPROFILEDRIVEN")?;
            old.rules.iter().find(|o| named(o, r)).or_else(|| old.rules.iter().find(|o| renamed(o, r)))
        }).collect();
        for (i, o) in was.iter().enumerate().filter_map(|(i, o)| Some((i, (*o)?))) {
            if b.rules[i].get(imp::BASIS).is_none()
                && let Some(basis) = o.get(imp::BASIS).map(str::to_string).or_else(|| imp::basis_of(o, &old.stack, &old.impedance))
            {
                b.rules[i].set(imp::BASIS, basis);
            }
            said.extend(changed_sizes(b, i, o, old));
        }
    }
    if !said.is_empty() && let Some(out) = result.as_object_mut() {
        let list = out.entry("warnings").or_insert_with(|| json!([]));
        if let Some(list) = list.as_array_mut() {
            list.extend(said.into_iter().map(Value::from));
        }
    }
}

/// What to say of rule `i` of `b`, which was `o` on `old`, where its impedance sizes come from
/// elsewhere now.
fn changed_sizes(b: &pcb::Board, i: usize, o: &Rule, old: &pcb::Board) -> Vec<String> {
    let r = &b.rules[i];
    let bottom = |b: &pcb::Board| b.stack.layers.iter().rev().find(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).and_then(|l| l.layer);
    let (end, old_end) = (bottom(b), bottom(old));
    let before = imp::sources(o, &old.stack, &old.impedance);
    // The bottom layer is the bottom layer however many there are.
    let then = |l: pcb::Layer| before.iter().find(|(x, _)| if Some(l) == end { Some(*x) == old_end } else { *x == l && Some(*x) != old_end }).map(|x| &x.1);
    let (mut ours, mut stale, mut back) = (vec![], vec![], vec![]);
    for (l, now) in imp::sources(r, &b.stack, &b.impedance) {
        let name = b.stack.layers.iter().find(|x| x.layer == Some(l)).map_or_else(String::new, |x| x.name.clone());
        match now {
            ref n if then(l) == Some(n) => {}
            Source::Altium => back.push(name),
            Source::Ours(..) => ours.push(name),
            Source::Stale(why) => stale.push((name, why)),
        }
    }
    let (rule, profile) = (r.name(), r.get("IMPEDANCEPROFILE").unwrap_or(""));
    let mut out = vec![];
    if !ours.is_empty() {
        out.push(format!("rule `{rule}` now asks for the sizes impedance profile {profile} gives on {}, not those Altium worked out: run pcb.drc to find tracks to widen or narrow", ours.join(", ")));
    }
    if let Some((_, why)) = stale.first() {
        let on: Vec<&str> = stale.iter().map(|x| x.0.as_str()).collect();
        out.push(format!("rule `{rule}` keeps the sizes Altium worked out for an earlier stack or profile on {}, so pcb.drc cannot tell whether tracks there meet {profile}: {why}. Mend the profile with pcb.impedance.profile, or name another in the rule with rules.set", on.join(", ")));
    }
    if !back.is_empty() {
        out.push(format!("rule `{rule}` asks for the sizes Altium worked out again on {}: the stack and profile there are as they were in Altium", back.join(", ")));
    }
    out
}

cmd!(PCB_IMPEDANCE, "pcb.impedance", "Impedance Profiles", "List the board's impedance profiles, each solved on every signal layer: the track `width` (and `gap` for a differential pair) that hits the target, the impedance `z` that width really gives, the structure (microstrip on an outer layer, stripline between two planes), the `references` it is worked out against (the nearest planes, or the layers picked) and the dielectric height and Dk used. A `warning` says when no plane is beside the layer. Widths follow the stack: change a dielectric and the numbers change. `profile` picks one. Lengths are in nm.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A { #[serde(default)] board: usize, profile: Option<String> }
        let a: A = params("pcb.impedance", v)?;
        let b = board(s, a.board)?;
        let list: Vec<Value> = match a.profile {
            Some(n) => vec![report(&b.stack, &b.impedance[find(b, &n)?])],
            None => b.impedance.iter().map(|p| report(&b.stack, p)).collect(),
        };
        Ok(json!({"profiles": list}))
    });

cmd!(PCB_IMPEDANCE_PROFILE, "pcb.impedance.profile", "Impedance Profile", "Make or change a named impedance profile, as on the Layer Stack Manager's Impedance tab. `target` is the impedance in ohms (50, \"90R\"); `differential` true makes it an edge-coupled pair whose target is the pair's differential impedance, solved with a 0.15 mm gap unless `gap` fixes another (\"0.2mm\") or `gap_ratio` makes it a multiple of the solved width (2 for gap = 2 x width); null goes back to the 0.15 mm default. `solder_mask` true puts outer-layer tracks under the stack's solder mask, with its thickness and Dk (10 um and 3.5 where the stack does not say); by default they are bare copper. Widths come from a field solution of the cross-section, to 1 % in impedance for the heights, Dk and copper given. Each signal layer uses the nearest plane above and below as its references, and with no plane at all the copper next to it; `layer` with `top_ref` / `bottom_ref` (a layer name, number, or \"none\") changes that for one layer, and `off` true leaves the layer out. `rename` gives it a new name. Returns the profile solved on every layer, as pcb.impedance.", edits: true,
    example: json!({"board": 0, "name": "90R USB", "target": "90R", "differential": true}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A {
            #[serde(default)] board: usize,
            name: String,
            target: Option<Value>,
            differential: Option<bool>,
            solder_mask: Option<bool>,
            #[serde(default, deserialize_with = "some")] gap: Option<Option<Len>>,
            #[serde(default, deserialize_with = "some_f")] gap_ratio: Option<Option<f64>>,
            layer: Option<LayerArg>,
            top_ref: Option<LayerArg>,
            bottom_ref: Option<LayerArg>,
            off: Option<bool>,
            rename: Option<String>,
        }
        fn some<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<Len>>, D::Error> {
            Option::<Len>::deserialize(d).map(Some)
        }
        fn some_f<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<f64>>, D::Error> {
            Option::<f64>::deserialize(d).map(Some)
        }
        let a: A = params("pcb.impedance.profile", v)?;
        let name = a.name.trim().to_string();
        if name.is_empty() {
            return Err(Error::Refused("give the profile a name, such as \"50R\" or \"90R USB\"".into()));
        }
        let b = board(s, a.board)?;
        if b.stack.layers.iter().all(|l| l.kind != StackKind::Signal) {
            return Err(Error::Refused("the board's stack has no signal layers (set one up with pcb.stackup {\"layers\": 2})".into()));
        }
        let at = find(b, &name).ok();
        let mut p = match at {
            Some(i) => b.impedance[i].clone(),
            None => ImpedanceProfile {
                name: name.clone(),
                differential: false,
                target: target(a.target.as_ref().ok_or_else(|| Error::Refused(format!("a new profile needs a target: {{\"name\": \"{name}\", \"target\": 50}}")))?)?,
                ..Default::default()
            },
        };
        if let Some(t) = &a.target {
            p.target = target(t)?;
        }
        if let Some(d) = a.differential {
            p.differential = d;
        }
        if let Some(m) = a.solder_mask {
            p.solder_mask = m;
        }
        if matches!((&a.gap, &a.gap_ratio), (Some(Some(_)), Some(Some(_)))) {
            return Err(Error::Refused("give either `gap` or `gap_ratio`, not both".into()));
        }
        // A fixed gap and a ratio replace each other; null on either goes back to the default.
        if let Some(g) = a.gap {
            if g.is_some_and(|g| g.0 <= 0) {
                return Err(Error::Refused("gap must be more than 0 (or null for the 0.15 mm default)".into()));
            }
            p.gap = g.map(|g| g.0);
            p.gap_ratio = None;
        }
        if let Some(r) = a.gap_ratio {
            if r.is_some_and(|r| !(r > 0.0 && r <= 20.0)) {
                return Err(Error::Refused("gap_ratio is the gap over the width, more than 0 and at most 20 (2 for gap = 2 x width)".into()));
            }
            p.gap_ratio = r;
            p.gap = None;
        }
        if (p.gap.is_some() || p.gap_ratio.is_some()) && !p.differential {
            return Err(Error::Refused("only a differential profile has a gap: add \"differential\": true".into()));
        }
        if let Some(r) = a.rename {
            let r = r.trim().to_string();
            if r.is_empty() || b.impedance.iter().enumerate().any(|(i, x)| Some(i) != at && x.name.eq_ignore_ascii_case(&r)) {
                return Err(Error::Refused(format!("\"{r}\" is empty or another profile's name: pick a new one")));
            }
            p.name = r;
        }
        match a.layer {
            Some(l) => {
                let l = copper(b, &l)?;
                let si = b.stack.layers.iter().position(|x| x.layer == Some(l)).unwrap_or(0);
                if b.stack.layers[si].kind != StackKind::Signal {
                    return Err(Error::Refused(format!("{} is a plane: a profile routes on signal layers", b.stack.layers[si].name)));
                }
                let (dt, db) = imp::default_refs(&b.stack, si);
                let old = p.layers.iter().position(|x| x.layer == l);
                let mut pl = old.map_or(ProfileLayer { layer: l, off: false, top_ref: dt, bottom_ref: db }, |i| p.layers[i].clone());
                if let Some(t) = &a.top_ref {
                    pl.top_ref = reference(b, t)?;
                }
                if let Some(t) = &a.bottom_ref {
                    pl.bottom_ref = reference(b, t)?;
                }
                if let Some(o) = a.off {
                    pl.off = o;
                }
                match old {
                    Some(i) => p.layers[i] = pl,
                    None => p.layers.push(pl),
                }
                // A layer set back to its defaults needs no entry.
                p.layers.retain(|x| x.off || (x.top_ref, x.bottom_ref) != b.stack.layers.iter().position(|y| y.layer == Some(x.layer)).map_or((None, None), |i| imp::default_refs(&b.stack, i)));
            }
            None if a.top_ref.is_some() || a.bottom_ref.is_some() || a.off.is_some() => {
                return Err(Error::Refused("say which `layer` top_ref, bottom_ref or off is for".into()));
            }
            None => {}
        }
        let out = report(&b.stack, &p);
        let b = board_mut(s, a.board)?;
        match at {
            Some(i) => b.impedance[i] = p,
            None => b.impedance.push(p),
        }
        Ok(out)
    });

cmd!(PCB_IMPEDANCE_DELETE, "pcb.impedance.delete", "Delete Impedance Profile", "Remove a named impedance profile from the board. Rules that referred to it fall back to their own widths.", edits: true,
    example: json!({"board": 0, "name": "50R"}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A { #[serde(default)] board: usize, name: String }
        let a: A = params("pcb.impedance.delete", v)?;
        let i = find(board(s, a.board)?, &a.name)?;
        let p = board_mut(s, a.board)?.impedance.remove(i);
        Ok(json!({"deleted": p.name}))
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn profiles_solve_follow_the_stack_and_save() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        let e = s.run("pcb.impedance", json!({"board": 0, "profile": "50R"})).unwrap_err().to_string();
        assert!(e.contains("pcb.impedance.profile"), "{e}");
        assert!(s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R"})).unwrap_err().to_string().contains("target"));
        let r = s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": "50 ohm"})).unwrap();
        let top = &r["layers"][0];
        assert_eq!(top["structure"], "microstrip");
        assert!((top["z"].as_f64().unwrap() - 50.0).abs() < 0.3, "{r}");
        let w0 = top["width"].as_i64().unwrap();

        // A thicker top dielectric widens the track.
        let rows = s.run("pcb.stackup.layer", json!({"board": 0})).unwrap();
        let diel = rows["layers"].as_array().unwrap().iter().position(|l| l["kind"] == "dielectric").unwrap();
        s.run("pcb.stackup.layer", json!({"board": 0, "layer": diel, "thickness": "0.8mm"})).unwrap();
        let r = s.run("pcb.impedance", json!({"board": 0, "profile": "50r"})).unwrap();
        assert!(r["profiles"][0]["layers"][0]["width"].as_i64().unwrap() > w0, "{r}");

        let d = s.run("pcb.impedance.profile", json!({"board": 0, "name": "90R USB", "target": 90, "differential": true, "gap": "0.2mm"})).unwrap();
        assert_eq!(d["layers"][0]["gap"], 200_000);
        assert!((d["layers"][0]["z"].as_f64().unwrap() - 90.0).abs() < 0.5, "{d}");
        assert!(s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "gap": "0.2mm"})).unwrap_err().to_string().contains("differential"));
        // A ratio replaces the fixed gap; null goes back to the 0.15 mm default.
        let d = s.run("pcb.impedance.profile", json!({"board": 0, "name": "90R USB", "gap_ratio": 1.0})).unwrap();
        assert_eq!(d["layers"][0]["gap"], d["layers"][0]["width"], "{d}");
        assert_eq!((d["gap"].clone(), d["gap_ratio"].clone()), (json!(null), json!(1.0)), "{d}");
        let d = s.run("pcb.impedance.profile", json!({"board": 0, "name": "90R USB", "gap_ratio": null})).unwrap();
        assert_eq!(d["layers"][0]["gap"], 150_000, "{d}");
        assert!(s.run("pcb.impedance.profile", json!({"board": 0, "name": "90R USB", "gap": "0.2mm", "gap_ratio": 2})).unwrap_err().to_string().contains("either"));
        assert!(s.run("pcb.impedance.profile", json!({"board": 0, "name": "90R USB", "gap_ratio": 0})).is_err());

        // Bottom layer referenced to nothing cannot be solved, and says so; "off" drops it.
        let r = s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "layer": "bottom", "top_ref": "none"})).unwrap();
        let last = r["layers"].as_array().unwrap().last().unwrap().clone();
        assert!(last["error"].as_str().unwrap().contains("top_ref"), "{r}");
        let n = r["layers"].as_array().unwrap().len();
        let r = s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "layer": "bottom", "off": true})).unwrap();
        assert_eq!(r["layers"].as_array().unwrap().len(), n - 1);
        assert!(s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "top_ref": "top"})).is_err());

        // Saved in the .ccpcb and read back.
        let dir = std::env::temp_dir().join(format!("coppercraft-impedance-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        let mut t = crate::session();
        t.run("project.open", json!({"path": dir.join("t.ccprj")})).unwrap();
        assert_eq!(t.project.boards[0].impedance, s.project.boards[0].impedance);
        assert_eq!(t.project.boards[0].impedance.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);

        s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "rename": "50R SE"})).unwrap();
        assert!(s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R SE", "rename": "90r usb"})).is_err());
        assert_eq!(s.run("pcb.impedance.delete", json!({"board": 0, "name": "50r se"})).unwrap()["deleted"], "50R SE");
        assert!(s.run("pcb.impedance.delete", json!({"board": 0, "name": "50R SE"})).unwrap_err().to_string().contains("90R USB"));
    }
}
