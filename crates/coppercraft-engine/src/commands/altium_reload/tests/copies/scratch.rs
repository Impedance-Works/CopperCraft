use super::*;
use std::io::Write as _;

fn edit_sheet(prj: &Path, file: &str) {
    let mut a = crate::session();
    a.run("project.import_altium", json!({"path": prj})).unwrap();
    let k = a.project.sheets.iter().position(|s| s.file.ends_with(file)).unwrap();
    a.run("sch.place.text", json!({"sheet": k, "at": ["1000mil","3000mil"], "text": "EDITED IN ALTIUM"})).unwrap();
    let tmp = prj.parent().unwrap().parent().unwrap().join("edit-tmp");
    a.run("export.altium", json!({"dir": tmp, "overwrite": true})).unwrap();
    std::fs::copy(tmp.join(file), prj.parent().unwrap().join(file)).unwrap();
}

#[test]
fn rv_added_sheet() {
    let b = Bench::new("rv-added");
    let mut s = b.open();
    s.run("sch.sheet.add", json!({"name": "Extra"})).unwrap();
    let out = b.root.join("out");
    export(&mut s, &out, json!({})).unwrap();
    let was = std::fs::read(out.join("Extra.SchDoc")).unwrap();
    edit_sheet(&out.join("L.PrjPcb"), "Extra.SchDoc");
    let edited = std::fs::read(out.join("Extra.SchDoc")).unwrap();
    assert!(edited != was);
    let r = export(&mut s, &out, json!({}));
    assert!(std::fs::read(out.join("Extra.SchDoc")).unwrap() == edited, "the edit made in Altium was written over");
    assert!(r.unwrap_err().to_string().contains("Extra.SchDoc"));
}

#[test]
fn rv_folder_gone() {
    let b = Bench::new("rv-gone");
    drop(b.open());
    let file = b.cc().join("L.ccprj");
    std::fs::remove_dir_all(b.cc().join("altium-originals")).unwrap();
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let mut s = b.elsewhere(&file, "fresh");
    let r = export(&mut s, &b.root.join("out"), json!({}));
    assert!(r.is_err(), "new files were written: {:?}", r.map(|r| r["warnings"].clone()));
}

#[test]
fn rv_hostile_at() {
    let b = Bench::new("rv-at");
    let mut s = b.open();
    s.run("pcb.place.via", json!({"board": 0, "at": ["50mm", "20mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
    s.run("project.save", json!({})).unwrap();
    export(&mut s, &b.root.join("out"), json!({})).unwrap();
    let dir = b.cc().join("altium-originals");
    let f = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().starts_with("export-")).unwrap();
    let mut v = record(&f);
    v["at"] = json!(u64::MAX);
    let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    gz.write_all(&serde_json::to_vec(&v).unwrap()).unwrap();
    std::fs::write(&f, gz.finish().unwrap()).unwrap();
    let mut t = b.told(&b.cc().join("L.ccprj"), "theirs", &b.prj);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| export(&mut t, &b.root.join("out2"), json!({})).map(|r| r["warnings"].clone())));
    assert!(r.is_ok(), "the export panicked");
}

#[test]
fn rv_bomb() {
    let b = Bench::new("rv-bomb");
    let mut s = b.open();
    s.run("pcb.place.via", json!({"board": 0, "at": ["50mm", "20mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
    s.run("project.save", json!({})).unwrap();
    export(&mut s, &b.root.join("out"), json!({})).unwrap();
    let dir = b.cc().join("altium-originals");
    let f = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().starts_with("export-")).unwrap();
    let called = f.file_name().unwrap().to_string_lossy().into_owned();
    let of = called.strip_prefix("export-").unwrap().split('-').next().unwrap().to_string();
    let v = record(&f);
    let mb = 100usize;
    let mut total = 0;
    for k in 0..12 {
        let mut v = v.clone();
        v["files"]["Board.PcbDoc"] = json!(format!("{k:064x}"));
        let files: BTreeMap<String, String> = serde_json::from_value(v["files"].clone()).unwrap();
        let key = coppercraft_model::AltiumLink { files, ..Default::default() }.folder(Path::new("")).to_string_lossy().into_owned();
        v["sheets"] = json!(["A".repeat(mb << 20)]);
        let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::best());
        gz.write_all(&serde_json::to_vec(&v).unwrap()).unwrap();
        let gz = gz.finish().unwrap();
        total += gz.len();
        std::fs::write(dir.join(format!("export-{of}-{key}.json.gz")), gz).unwrap();
    }
    let rss = || std::fs::read_to_string("/proc/self/status").unwrap_or_default().lines().filter(|l| l.starts_with("VmHWM") || l.starts_with("VmRSS")).map(str::to_string).collect::<Vec<_>>();
    println!("BOMB gz {total} bytes, before {:?}", rss());
    let t0 = std::time::Instant::now();
    let t = b.elsewhere(&b.cc().join("L.ccprj"), "victim");
    println!("BOMB opened in {:?}, after {:?}", t0.elapsed(), rss());
    let store = t.project.altium.as_ref().unwrap().folder(&b.root.join("victim")).join("exports.json");
    // Set these to the limit chosen, and make the records smaller to fit it.
    assert!(std::fs::metadata(store).map_or(0, |m| m.len()) < 200 << 20, "over 200 MB unpacked into the store");
}

#[test]
fn rv_two_people() {
    let b = Bench::new("rv-two");
    let mut s = b.open();
    s.run("pcb.place.via", json!({"board": 0, "at": ["50mm", "20mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
    s.run("project.save", json!({})).unwrap();
    copy_dir(&b.cc(), &b.root.join("two"));
    export(&mut s, &b.root.join("o1"), json!({})).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    let mut t = b.told(&b.root.join("two/L.ccprj"), "st2", &b.prj);
    export(&mut t, &b.root.join("o2"), json!({})).unwrap();
    for n in all_kept(&b.cc()).iter().filter(|n| n.starts_with("export-")) {
        let other = std::fs::read(b.root.join("two/altium-originals").join(n));
        let Ok(other) = other else { continue };
        assert!(other == std::fs::read(b.cc().join("altium-originals").join(n)).unwrap(), "{n} has other bytes in each: git cannot join them");
    }
}

#[cfg(unix)]
#[test]
fn rv_left_out_listed() {
    let b = Bench::new("rv-leftout");
    std::fs::write(b.root.join("lib"), "shared lib").unwrap();
    std::os::unix::fs::symlink(b.root.join("lib"), b.altium().join("S.PcbLib")).unwrap();
    let t = std::fs::read_to_string(&b.prj).unwrap();
    std::fs::write(&b.prj, format!("{t}\r\n[Document60]\r\nDocumentPath=S.PcbLib\r\n")).unwrap();
    let mut s = b.open();
    let out = b.root.join("out");
    let r = export(&mut s, &out, json!({})).unwrap();
    assert!(r["files"].to_string().contains("S.PcbLib"));
    std::fs::write(out.join("S.PcbLib"), "edited").unwrap();
    let r = export(&mut s, &out, json!({}));
    assert_eq!(std::fs::read_to_string(out.join("S.PcbLib")).unwrap(), "edited", "ok={}", r.is_ok());
}
