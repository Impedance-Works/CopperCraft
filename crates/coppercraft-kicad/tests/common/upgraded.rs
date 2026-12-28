//! Projects of the corpus as KiCad 10 has them.

use crate::common::run;
use std::path::{Path, PathBuf};

/// The projects of the corpus that have a schematic.
pub fn corpus() -> Vec<PathBuf> {
    let Some(root) = std::env::var_os("COPPERCRAFT_KICAD_CORPUS") else { return vec![] };
    let only = std::env::var("COPPERCRAFT_KICAD_BOARD").unwrap_or_default();
    let mut out = files_below(Path::new(&root), "kicad_pro");
    out.retain(|p| p.with_extension("kicad_sch").is_file() && p.to_string_lossy().contains(&only));
    out
}

fn files_below(root: &Path, ending: &str) -> Vec<PathBuf> {
    let (mut open, mut out) = (vec![root.to_path_buf()], vec![]);
    while let Some(d) = open.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                open.push(p);
            } else if p.extension().is_some_and(|x| x == ending) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if e.file_type().unwrap().is_dir() {
            copy(&p, &to.join(e.file_name()));
        } else if p.extension().is_some_and(|x| ["kicad_sch", "kicad_pcb", "kicad_pro", "kicad_dru"].iter().any(|k| x == *k)) {
            std::fs::write(to.join(e.file_name()), std::fs::read(&p).unwrap()).unwrap();
        }
    }
}

/// KiCad 10 keeps bus aliases in the project file, and `kicad-cli sch upgrade` takes them out of the
/// sheets without putting them there (its window does), so do that first.
fn keep_aliases(dir: &Path, pro: &Path) {
    let mut settings: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(pro).unwrap()).unwrap();
    for sch in files_below(dir, "kicad_sch") {
        let root = coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(sch).unwrap()).unwrap();
        for a in root.find_all("bus_alias") {
            let Some(coppercraft_kicad::sexpr::Node::List(members)) = a.find("members") else { continue };
            settings["schematic"]["bus_aliases"][a.arg(0).unwrap()] = members.iter().skip(1).filter_map(|m| m.text()).collect();
        }
    }
    std::fs::write(pro, settings.to_string()).unwrap();
}

/// A copy of the project `pro` in `dir`, in the format of KiCad 10.
pub fn upgraded(cli: &Path, pro: &Path, dir: &Path) -> PathBuf {
    copy(pro.parent().unwrap(), dir);
    let here = dir.join(pro.file_name().unwrap());
    keep_aliases(dir, &here);
    for (ending, kind) in [("kicad_sch", "sch"), ("kicad_pcb", "pcb")] {
        for file in files_below(dir, ending) {
            run(cli, &[kind, "upgrade", file.to_str().unwrap()]);
        }
    }
    here
}
