//! One row of the Layer Stack Manager: a copper layer's name, kind and weight, or a dielectric's
//! thickness, material and Dk.

use super::board_mut;
use crate::{Command, Error, params};
use coppercraft_model::copper;
use coppercraft_model::geom::to_mm;
use coppercraft_model::pcb::{self, Ply, StackKind};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_STACKUP_LAYER]
}

/// Whether `v` is a copper weight such as `"1oz"`, not a length.
fn is_weight(v: &Value) -> bool {
    v.as_str().is_some_and(|s| s.trim().to_ascii_lowercase().ends_with("oz"))
}

fn row(i: usize, l: &pcb::StackLayer) -> Value {
    let kind = match l.kind {
        StackKind::Signal => "signal",
        StackKind::Plane => "plane",
        StackKind::Dielectric => "dielectric",
        StackKind::SolderMask => "solder_mask",
        StackKind::Overlay => "overlay",
        StackKind::Paste => "paste",
    };
    json!({"index": i, "name": l.name, "kind": kind, "thickness_mm": to_mm(l.thickness), "material": l.material, "dk": l.dielectric_constant, "type": l.ply})
}

cmd!(PCB_STACKUP_LAYER, "pcb.stackup.layer", "Edit Stack Layer", "Change one layer of the stack, picked by `layer` (its name, or its row number from the top as pcb.stackup.layer with only `board` lists them): `thickness` (\"0.2mm\"; on copper also a weight like \"1oz\", which other layers refuse), `dk` (the dielectric constant, 4.5 for FR-4, for impedance, on a dielectric or solder mask), `material` (\"FR-4\", \"Prepreg 2116\"), a distinct `name`, or `kind` (\"signal\" or \"plane\" for copper: a plane takes no tracks, and one made a signal layer keeps its polygons, \"core\" or \"prepreg\" for a dielectric, which also sets its material). The board's finished thickness follows; pcb.stackup sets the layer count.", edits: true,
    example: json!({"board": 0, "layer": "Core", "thickness": "1.4mm", "dk": 4.6}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, layer: Option<Value>, thickness: Option<Value>, dk: Option<f64>, material: Option<String>, name: Option<String>, kind: Option<String> }
        let a: A = params("pcb.stackup.layer", v)?;
        let b = board_mut(s, a.board)?;
        let list = || b.stack.layers.iter().enumerate().map(|(i, l)| row(i, l)).collect::<Vec<_>>();
        let Some(which) = a.layer else { return Ok(json!({"layers": list(), "thickness_mm": to_mm(b.thickness())})) };
        let names = || b.stack.layers.iter().map(|l| l.shown()).collect::<Vec<_>>().join(", ");
        let i = match &which {
            Value::Number(n) => n.as_u64().map(|n| n as usize).filter(|n| *n < b.stack.layers.len()),
            Value::String(n) => b.stack.layers.iter().position(|l| l.is_named(n)).or_else(|| {
                // "Core" is "Core 1" on a board with one core.
                let mut hits = (0..b.stack.layers.len()).filter(|i| b.stack.layers[*i].name.strip_suffix(" 1").is_some_and(|x| x.eq_ignore_ascii_case(n.trim())));
                hits.next().filter(|_| !b.stack.layers.iter().any(|l| l.name.eq_ignore_ascii_case(&format!("{} 2", n.trim()))))
            }),
            _ => None,
        }
        .ok_or_else(|| Error::Refused(format!("no stack layer {which}: give a name ({}) or a row number from 0", names())))?;
        let is_copper = matches!(b.stack.layers[i].kind, StackKind::Signal | StackKind::Plane);
        let nth = b.stack.layers[..i].iter().filter(|l| l.kind == StackKind::Dielectric).count();
        let (was, dielectric) = ((b.stack.layers[i].thickness, b.stack.layers[i].dielectric_constant), b.stack.layers[i].kind == StackKind::Dielectric);
        let new_name = a.name.as_deref().map(|n| n.trim().to_string());
        if let Some(n) = &new_name && n.is_empty() {
            return Err(Error::Refused("a stack layer needs a name".into()));
        }
        if let Some(n) = &new_name && b.stack.layers.iter().enumerate().any(|(j, l)| j != i && l.is_named(n)) {
            return Err(Error::Refused(format!("another stack layer is already called `{n}`: give this layer a name of its own")));
        }
        let before = b.thickness();
        let mut plane = None;
        let l = &mut b.stack.layers[i];
        if let Some(t) = &a.thickness {
            if !is_copper && is_weight(t) {
                return Err(Error::Refused(format!("{} is not copper, so give its thickness as a length like \"0.1mm\", not a copper weight {t}", l.name)));
            }
            let t = super::stackup::copper(t).map_err(|_| Error::Refused(format!("thickness `{t}`: write it like \"0.2mm\", \"8mil\" or, on copper, \"1oz\"")))?;
            let (lo, hi) = if is_copper { (5_000, 210_000) } else { (10_000, 3_000_000) };
            if !(lo..=hi).contains(&t) {
                return Err(Error::Refused(format!("{:.3} mm is outside {:.3} to {:.2} mm for {} {}", to_mm(t), to_mm(lo), to_mm(hi), if is_copper { "copper layer" } else { "layer" }, l.name)));
            }
            l.thickness = t;
        }
        if let Some(dk) = a.dk {
            if !dielectric && l.kind != StackKind::SolderMask {
                return Err(Error::Refused(format!("{} is {}, so it has no Dk; give dk to a dielectric or a solder mask", l.name, if is_copper { "copper" } else { "not a dielectric" })));
            }
            if !(1.0..=15.0).contains(&dk) {
                return Err(Error::Refused(format!("Dk {dk} is outside 1 to 15 (FR-4 is about 4.5)")));
            }
            l.dielectric_constant = Some(dk);
        }
        if let Some(m) = a.material {
            l.material = m.trim().to_string();
        }
        if let Some(n) = new_name {
            l.name = n;
        }
        if let Some(k) = a.kind.map(|k| k.trim().to_ascii_lowercase()) {
            match (is_copper, k.as_str()) {
                (true, "signal" | "plane") => plane = Some(k == "plane"),
                (false, "core") if l.kind == StackKind::Dielectric => (l.ply, l.material) = (Some(Ply::Core), "FR-4 Core".into()),
                (false, "prepreg") if l.kind == StackKind::Dielectric => (l.ply, l.material) = (Some(Ply::Prepreg), "FR-4 Prepreg".into()),
                _ => return Err(Error::Refused(format!("{} cannot be kind `{k}`: copper takes \"signal\" or \"plane\", a dielectric \"core\" or \"prepreg\"", l.name))),
            }
        }
        let now = (l.thickness, l.dielectric_constant);
        if let Some(plane) = plane {
            let p = b.stack.layers[..i].iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).count();
            copper::set_plane(b, p, plane);
        }
        let out = row(i, &b.stack.layers[i]);
        if let Some(c) = b.stackup.as_mut() {
            // A Dk given for one that was assumed fills a gap; any other change departs from the fab's page.
            let filled = dielectric && a.dk.is_some() && c.assumed.contains(&nth);
            if filled {
                c.assumed.retain(|x| *x != nth);
            }
            c.changed |= was.0 != now.0 || (was.1 != now.1 && !filled);
        }
        let t = b.thickness();
        // Only an edit that moves the board further out: a thin imported board stays editable.
        if (t < 200_000 && t < before) || (t > 3_200_000 && t > before) {
            let fix = if t < 200_000 { "thicker" } else { "thinner" };
            return Err(Error::Refused(format!("the board would be {:.2} mm thick; fabs build from 0.2 to 3.2 mm, so make a layer {fix}", to_mm(t))));
        }
        Ok(json!({"layer": out, "thickness_mm": to_mm(t)}))
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_dielectric_gets_thickness_and_dk_and_copper_a_weight() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let rows = s.run("pcb.stackup.layer", json!({"board": 0})).unwrap();
        let rows = rows["layers"].as_array().unwrap();
        let diel = rows.iter().find(|r| r["kind"] == "dielectric").unwrap()["name"].as_str().unwrap().to_string();
        let cu = rows.iter().find(|r| r["kind"] == "signal").unwrap()["index"].as_u64().unwrap();
        let before = s.project.boards[0].thickness();
        let r = s.run("pcb.stackup.layer", json!({"board": 0, "layer": diel, "thickness": "1.2mm", "dk": 4.2, "material": "FR-4 Core"})).unwrap();
        assert_eq!((r["layer"]["thickness_mm"].as_f64(), r["layer"]["dk"].as_f64()), (Some(1.2), Some(4.2)));
        assert_ne!(s.project.boards[0].thickness(), before);
        let r = s.run("pcb.stackup.layer", json!({"board": 0, "layer": diel, "kind": "prepreg"})).unwrap();
        assert_eq!((r["layer"]["type"].as_str(), r["layer"]["material"].as_str()), (Some("prepreg"), Some("FR-4 Prepreg")));
        let r = s.run("pcb.stackup.layer", json!({"board": 0, "layer": cu, "thickness": "2oz", "kind": "plane"})).unwrap();
        assert_eq!((r["layer"]["thickness_mm"].as_f64(), r["layer"]["kind"].as_str()), (Some(0.07), Some("plane")));
        let e = s.run("pcb.stackup.layer", json!({"board": 0, "layer": cu, "dk": 4.0})).unwrap_err().to_string();
        assert!(e.contains("no Dk"), "{e}");
        let e = s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Nope"})).unwrap_err().to_string();
        assert!(e.contains(&diel), "{e}");
        assert!(s.run("pcb.stackup.layer", json!({"board": 0, "layer": diel, "thickness": "4mm"})).is_err());
    }

    #[test]
    fn a_copper_weight_is_refused_on_a_paste_layer() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let paste = coppercraft_model::pcb::StackLayer {
            layer: Some(coppercraft_model::pcb::Layer::TopPaste),
            name: "Top Paste".into(),
            kind: coppercraft_model::pcb::StackKind::Paste,
            thickness: 0,
            material: String::new(),
            dielectric_constant: None,
            ply: None,
            altium: None,
        };
        s.project.boards[0].stack.layers.push(paste);
        let e = s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Top Paste", "thickness": "1oz"})).unwrap_err().to_string();
        assert!(e.contains("Top Paste") && e.contains("copper") && e.contains("1oz"), "{e}");
        s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Top Paste", "thickness": "0.1mm"})).unwrap();
    }

    /// An imported plane has a number of its own. Made a signal layer it takes tracks and keeps its
    /// polygon and vias, and made a plane again it is the one it was.
    #[test]
    fn an_imported_plane_made_a_signal_layer_takes_tracks() {
        use coppercraft_model::pcb::{Kind, Layer};
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": ["Top", {"name": "GND", "kind": "plane"}, "Mid", "Bottom"]})).unwrap();
        let rows = s.project.boards[0].stack.layers.iter_mut().filter(|l| l.name == "GND");
        rows.for_each(|l| (l.layer, l.altium) = (Some(Layer::Plane(0)), Some(39)));
        s.run("pcb.pour.add", json!({"board": 0, "layer": 1, "net": "GND", "settings": {"remove_islands": false}, "points": [["1mm", "1mm"], ["39mm", "1mm"], ["39mm", "29mm"], ["1mm", "29mm"]]})).unwrap();
        let pour = |s: &crate::Session| s.project.boards[0].items.iter().find_map(|i| if let Kind::Pour(p) = &i.kind { Some(p.layer) } else { None });
        assert_eq!(pour(&s), Some(Layer::Plane(0)));
        let route = json!({"board": 0, "layer": 1, "from": ["5mm", "5mm"], "to_points": [["20mm", "5mm"]]});
        assert!(s.run("pcb.route.interactive", route.clone()).is_err());

        s.run("pcb.stackup.layer", json!({"board": 0, "layer": "GND", "kind": "signal"})).unwrap();
        assert_eq!(pour(&s), Some(Layer::Copper(1)));
        s.refill_pours = false;
        s.run("pcb.route.interactive", route).unwrap();
        assert!(s.project.boards[0].items.iter().any(|i| matches!(i.kind, Kind::Track { layer: Layer::Copper(1), .. })));
        assert_eq!(coppercraft_pour::stale(&s.project.boards[0]).len(), 1);

        s.undo();
        s.run("pcb.stackup.layer", json!({"board": 0, "layer": "GND", "kind": "plane"})).unwrap();
        assert_eq!(pour(&s), Some(Layer::Plane(0)));
    }
    #[test]
    fn dk_needs_a_dielectric_a_name_its_own_and_a_sane_board_thickness() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let paste = coppercraft_model::pcb::StackLayer {
            layer: Some(coppercraft_model::pcb::Layer::TopPaste),
            name: "Top Paste".into(),
            kind: coppercraft_model::pcb::StackKind::Paste,
            thickness: 0,
            material: String::new(),
            dielectric_constant: None,
            ply: None,
            altium: None,
        };
        s.project.boards[0].stack.layers.push(paste);
        let e = s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Top Paste", "dk": 3.5})).unwrap_err().to_string();
        assert!(e.contains("Top Paste") && e.contains("no Dk"), "{e}");
        assert_eq!(s.project.boards[0].stack.layers.last().unwrap().dielectric_constant, None);

        let e = s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Top Layer", "name": "Bottom Layer"})).unwrap_err().to_string();
        assert!(e.contains("Bottom Layer") && e.contains("name of its own"), "{e}");
        assert_eq!(s.project.boards[0].stack.layers[0].name, "Top Layer");

        let e = s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Core", "thickness": "0.01mm"})).unwrap_err().to_string();
        assert!(e.contains("0.2 to 3.2 mm") && e.contains("thicker"), "{e}");
        assert!(s.project.boards[0].thickness() > 1_000_000);

        for l in &mut s.project.boards[0].stack.layers {
            if l.name == "Core" {
                l.thickness = 10_000;
            }
        }
        s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Core", "dk": 4.2})).unwrap();
    }

    #[test]
    fn a_solder_mask_layer_has_a_dk() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let mask = coppercraft_model::pcb::StackLayer {
            layer: Some(coppercraft_model::pcb::Layer::TopSolder),
            name: "Top Solder".into(),
            kind: coppercraft_model::pcb::StackKind::SolderMask,
            thickness: 10_000,
            material: String::new(),
            dielectric_constant: None,
            ply: None,
            altium: None,
        };
        s.project.boards[0].stack.layers.push(mask);
        let r = s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Top Solder", "dk": 3.5})).unwrap();
        assert_eq!(r["layer"]["dk"], json!(3.5));
        assert_eq!(s.project.boards[0].stack.layers.last().unwrap().dielectric_constant, Some(3.5));
    }
}
