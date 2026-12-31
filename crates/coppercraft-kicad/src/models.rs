//! 3D models: a footprint named like one of KiCad's standard SMD chip footprints points at KiCad's
//! own model, through the `KICAD10_3DMODEL_DIR` variable KiCad defines.

use crate::sexpr::{Node, node};
use crate::util::{Unique, mm, sanitize};
use coppercraft_model::pcb::{Footprint, ModelPlacement};
use coppercraft_model::{Id, Project};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The STEP files of a project's embedded models as the export writes them, in a folder beside the
/// `.kicad_pro`.
#[derive(Default)]
pub(crate) struct Written {
    paths: HashMap<Id, String>,
    pub files: Vec<PathBuf>,
}

impl Written {
    /// Write the models the boards use to `<stem>.3dshapes` in `dir`.
    pub fn write(project: &Project, dir: &Path, stem: &str) -> std::io::Result<Written> {
        let used: std::collections::HashSet<Id> = project.boards.iter().flat_map(|b| &b.components).flat_map(|c| &c.footprint.bodies).filter_map(|b| b.model).collect();
        let (mut out, mut names, folder) = (Written::default(), Unique::default(), format!("{stem}.3dshapes"));
        for m in project.models.iter().filter(|m| used.contains(&m.id) && !m.step.is_empty()) {
            let name = names.take(&sanitize(Path::new(&m.name).file_stem().and_then(|s| s.to_str()).unwrap_or("")));
            let file = dir.join(&folder).join(format!("{name}.step"));
            std::fs::create_dir_all(dir.join(&folder))?;
            std::fs::write(&file, &m.step)?;
            out.paths.insert(m.id, format!("${{KIPRJMOD}}/{folder}/{name}.step"));
            out.files.push(file);
        }
        Ok(out)
    }

    /// The `(model ...)` nodes of a footprint: every model its bodies hold, else KiCad's stock one
    /// for a standard chip.
    pub fn nodes(&self, fp: &Footprint) -> Vec<Node> {
        let held: Vec<_> = fp.bodies.iter().filter(|b| b.has_model()).collect();
        if held.is_empty() {
            return model_path(&fp.name).map(|p| model_node(&p, &ModelPlacement::default())).into_iter().collect();
        }
        held.iter().filter_map(|b| {
            let path = b.model.map_or(Some(&b.file), |id| self.paths.get(&id))?;
            Some(model_node(path, &b.model_place()))
        }).collect()
    }

    /// The footprints on the boards with a model whose data the project does not have.
    pub fn missing(&self, project: &Project) -> Vec<String> {
        let gone = |fp: &&Footprint| fp.bodies.iter().any(|b| b.model.is_some_and(|id| !self.paths.contains_key(&id)));
        let mut names: Vec<&str> = project.boards.iter().flat_map(|b| &b.components).map(|c| &c.footprint).filter(gone).map(|f| f.name.as_str()).collect();
        names.sort();
        names.dedup();
        names.into_iter().map(|n| format!("footprint {n}: a 3D model has no STEP data in the project and is left out; attach the file to the part again (part.model.set) and run Update PCB")).collect()
    }
}

/// Imperial size code to the metric code KiCad puts in the name.
fn metric(imperial: &str) -> Option<&'static str> {
    Some(match imperial {
        "0201" => "0603",
        "0402" => "1005",
        "0603" => "1608",
        "0805" => "2012",
        "1206" => "3216",
        "1210" => "3225",
        "1812" => "4532",
        "2010" => "5025",
        "2512" => "6332",
        _ => return None,
    })
}

/// The KiCad model path for a footprint called `R_0603_1608Metric` (and the C, L, LED, D, F
/// families), when the name is exactly KiCad's.
pub fn model_path(footprint: &str) -> Option<String> {
    let mut parts = footprint.split('_');
    let (family, imperial, metric_code) = (parts.next()?, parts.next()?, parts.next()?);
    let dir = match family {
        "R" => "Resistor_SMD",
        "C" => "Capacitor_SMD",
        "L" => "Inductor_SMD",
        "LED" => "LED_SMD",
        "D" => "Diode_SMD",
        "F" => "Fuse",
        _ => return None,
    };
    if parts.next().is_some() || metric_code != format!("{}Metric", metric(imperial)?) {
        return None;
    }
    Some(format!("${{KICAD10_3DMODEL_DIR}}/{dir}.3dshapes/{footprint}.step"))
}

/// The `(model ...)` node for the file `path`. KiCad turns a model clockwise about X, Y and Z,
/// where our angles are counter-clockwise.
pub(crate) fn model_node(path: &str, at: &ModelPlacement) -> Node {
    let xyz = |v: [f64; 3]| node("xyz").num(v[0]).num(v[1]).num(v[2]);
    let [x, y, z] = at.rotation;
    node("model")
        .str(path)
        .child(node("offset").child(xyz([mm(at.offset.x), mm(at.offset.y), mm(at.dz)])))
        .child(node("scale").child(xyz(at.scale)))
        .child(node("rotate").child(xyz([x, y, z + at.angle].map(|v| 0.0 - v))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_chip_names_map_and_others_do_not() {
        assert_eq!(model_path("R_0603_1608Metric").unwrap(), "${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.step");
        assert!(model_path("LED_0805_2012Metric").unwrap().contains("LED_SMD.3dshapes"));
        assert!(model_path("R_0603_9999Metric").is_none());
        assert!(model_path("SOT-23-3").is_none());
        assert!(model_path("R_0603_1608Metric_Pad1.05x0.95mm").is_none());
    }

    /// Every mapped model exists in a local KiCad install (skipped when there is none).
    #[test]
    fn mapped_models_exist_in_kicad() {
        let root = std::path::Path::new("/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels");
        if !root.exists() {
            coppercraft_skips::skip("mapped_models_exist_in_kicad", "KiCad's installed 3D models");
            return;
        }
        for (f, i, m) in [("R", "0603", "1608"), ("C", "0402", "1005"), ("LED", "0805", "2012"), ("R", "1206", "3216")] {
            let name = format!("{f}_{i}_{m}Metric");
            let p = model_path(&name).unwrap().replace("${KICAD10_3DMODEL_DIR}", root.to_str().unwrap());
            assert!(std::path::Path::new(&p).exists(), "{p}");
        }
    }
}
