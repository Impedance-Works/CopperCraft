//! Temporary: export.altium over the originals, timed, with a hash of every file written.
use coppercraft_altium_import::zz;
use coppercraft_model::{Id, pcb::Kind};
use serde_json::json;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

fn find(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for p in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
        if p.is_dir() { find(&p, ext, out) } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) { out.push(p) }
    }
}
fn hash(b: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}
#[test]
fn zz_writeback() {
    let Some(root) = std::env::var_os("COPPERCRAFT_CORPUS").map(PathBuf::from) else { return };
    let mut dirs: Vec<_> = std::fs::read_dir(&root).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    for d in dirs {
        let board = d.file_name().unwrap().to_string_lossy().into_owned();
        let mut found = vec![];
        find(&d, "prjpcb", &mut found);
        if found.is_empty() { find(&d, "pcbdoc", &mut found) }
        found.sort();
        let tmp = std::env::temp_dir().join(format!("zz-writeback-{}", std::process::id()));
        let mut s = coppercraft_engine::session();
        s.altium_originals = Some(tmp.join("store"));
        zz("start");
        if let Err(e) = s.run("project.import_altium", json!({"path": found[0]})) {
            eprintln!("ZZ ===== {board} import: {e}");
            continue;
        }
        zz("== import");
        for round in ["untouched", "few", "many"] {
            let p = &mut s.project;
            if round != "untouched" {
                let mut next = p.next_id.max(1_000_000_000);
                let b = &mut p.boards[0];
                let all = round == "many";
                for (k, c) in b.components.iter_mut().enumerate() {
                    if all && k % 3 == 0 || k == 0 { c.placement.at.x += 1_000_000; }
                    if all && k % 7 == 0 || k == 1 { c.placement.rotation = (c.placement.rotation + 90.0).rem_euclid(360.0); }
                }
                b.nets[3].name += "_Z";
                let (mut n, mut new) = (0, vec![]);
                b.items.retain_mut(|i| {
                    if !matches!(i.kind, Kind::Track { .. } | Kind::Via(_)) { return true }
                    n += 1;
                    if n % 50 != 0 || !all && n > 500 { return true }
                    if n % 150 == 0 { return false }
                    if n % 100 == 0 {
                        let mut c = (**i).clone();
                        next += 1;
                        (c.id, c.origin) = (Id(next), None);
                        new.push(c.into());
                    }
                    if let Kind::Track { width, .. } = &mut i.kind { *width += 10_000 }
                    true
                });
                b.items.extend(new);
                p.next_id = next + 1;
            }
            zz("==");
            let t = std::time::Instant::now();
            let out = tmp.join(round);
            let r = s.run("export.altium", json!({"dir": out}));
            let ms = t.elapsed().as_secs_f64() * 1e3;
            zz("== left");
            match r {
                Ok(r) => {
                    eprintln!("ZZ ===== {board} {round}: {ms:.0} ms, changed {} deleted {} added {} warnings {}", r["changed"], r["deleted"], r["added"], r["warnings"].as_array().unwrap().len());
                    for f in r["files"].as_array().unwrap() {
                        let f = f.as_str().unwrap();
                        eprintln!("HASH {board} {round} {f} {:016x}", hash(&std::fs::read(out.join(f)).unwrap()));
                    }
                    let said = json!([r["warnings"], r["unwritten"], r["changed"], r["added"], r["deleted"]]).to_string().replace(&*tmp.to_string_lossy(), "");
                    eprintln!("HASH {board} {round} report {:016x}", hash(said.as_bytes()));
                }
                Err(e) => eprintln!("HASH {board} {round} refused {e}"),
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
