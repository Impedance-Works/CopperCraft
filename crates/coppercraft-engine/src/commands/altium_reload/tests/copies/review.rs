//! What is kept safe: work done in Altium, and a project that came from someone else.

use super::*;
use std::io::Write as _;

/// Change the sheet `file` beside `prj`, as work in Altium would.
fn edit_sheet(prj: &Path, file: &str) {
    let mut a = crate::session();
    a.run("project.import_altium", json!({"path": prj})).unwrap();
    let k = a.project.sheets.iter().position(|s| s.file.ends_with(file)).unwrap();
    a.run("sch.place.text", json!({"sheet": k, "at": ["1000mil","3000mil"], "text": "EDITED IN ALTIUM"})).unwrap();
    let tmp = prj.parent().unwrap().parent().unwrap().join("edit-tmp");
    a.run("export.altium", json!({"dir": tmp, "overwrite": true})).unwrap();
    std::fs::copy(tmp.join(file), prj.parent().unwrap().join(file)).unwrap();
}

/// The record in `file`, as it is.
fn record(file: &Path) -> Value {
    serde_json::from_reader(flate2::read::GzDecoder::new(std::fs::File::open(file).unwrap())).unwrap()
}

/// Put `v` beside a project as anyone could, named as a record of the state `of` is. The names go
/// by what the record holds, in the order the app writes it.
fn write_record(dir: &Path, of: &str, v: &Value) {
    let files: BTreeMap<String, String> = serde_json::from_value(v["files"].clone()).unwrap();
    let key = coppercraft_model::AltiumLink { files, ..Default::default() }.folder(Path::new("")).to_string_lossy().into_owned();
    let text = |name: &str| serde_json::to_string(&v[name]).unwrap();
    let text = format!(r#"{{"files":{},"at":{},"taken":{},"ours":{},"sheets":{},"boards":{}}}"#, text("files"), text("at"), text("taken"), text("ours"), text("sheets"), text("boards"));
    let held = coppercraft_model::file::sha256_hex(text.as_bytes());
    let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    gz.write_all(text.as_bytes()).unwrap();
    std::fs::write(dir.join(format!("export-{of}-{key}-{}.json.gz", &held[..16])), gz.finish().unwrap()).unwrap();
}

#[test]
fn an_edit_in_altium_to_a_sheet_added_here_is_not_written_over() {
    let b = Bench::new("review-added");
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
fn with_no_originals_and_no_copy_no_new_files_are_written_unasked() {
    let b = Bench::new("review-gone");
    drop(b.open());
    let file = b.cc().join("L.ccprj");
    std::fs::remove_dir_all(b.cc().join("altium-originals")).unwrap();
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let mut s = b.elsewhere(&file, "fresh");
    let r = export(&mut s, &b.root.join("out"), json!({}));
    let why = r.unwrap_err();
    assert!(why.contains("project.find_altium") && why.contains("new_files"), "{why}");
    assert!(export(&mut s, &b.root.join("out"), json!({"new_files": true})).is_ok());
}

#[test]
fn a_record_with_the_last_time_there_is_does_not_stop_an_export() {
    let b = Bench::new("review-at");
    let mut s = b.with_via();
    export(&mut s, &b.root.join("out"), json!({})).unwrap();
    let dir = b.cc().join("altium-originals");
    let f = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().starts_with("export-")).unwrap();
    let mut v = record(&f);
    v["at"] = json!(u64::MAX);
    let called = f.file_name().unwrap().to_string_lossy().into_owned();
    let of = called.strip_prefix("export-").unwrap().split('-').next().unwrap().to_string();
    // An id just as large, for the other sum.
    v["ours"].as_array_mut().unwrap().push(json!(u64::MAX));
    std::fs::remove_file(&f).unwrap();
    write_record(&dir, &of, &v);
    let mut t = b.told(&b.cc().join("L.ccprj"), "theirs", &b.prj);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| export(&mut t, &b.root.join("out2"), json!({})).map(|r| r["warnings"].clone())));
    assert!(r.is_ok(), "the export panicked");
}

/// Records beside a project that unpack to far more than they should: each too large one is left
/// out, and all of them together are bounded.
#[test]
fn records_that_unpack_to_too_much_do_not_fill_memory() {
    let b = Bench::new("review-bomb");
    let mut s = b.with_via();
    export(&mut s, &b.root.join("out"), json!({})).unwrap();
    let dir = b.cc().join("altium-originals");
    let f = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().starts_with("export-")).unwrap();
    let called = f.file_name().unwrap().to_string_lossy().into_owned();
    let of = called.strip_prefix("export-").unwrap().split('-').next().unwrap().to_string();
    let v = record(&f);
    std::fs::remove_file(&f).unwrap();
    // One over the limit of one record, then more than the limit of all of them.
    for (k, mb) in [40usize, 24, 24, 24, 24, 24, 24, 24].into_iter().enumerate() {
        let mut v = v.clone();
        v["files"]["Board.PcbDoc"] = json!(format!("{k:064x}"));
        v["sheets"] = json!(["A".repeat(mb << 20)]);
        write_record(&dir, &of, &v);
    }
    let t = b.elsewhere(&b.cc().join("L.ccprj"), "victim");
    let store = t.project.altium.as_ref().unwrap().folder(&b.root.join("victim")).join("exports.json");
    let kept = std::fs::metadata(store).map_or(0, |m| m.len());
    assert!(kept > 24 << 20 && kept < 130 << 20, "{kept} bytes in the store");
}

#[test]
fn two_people_who_export_the_same_make_no_file_twice_with_other_bytes() {
    let b = Bench::new("review-two");
    let mut s = b.with_via();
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
fn a_listed_file_that_links_out_of_the_folder_is_not_written_over() {
    let b = Bench::new("review-leftout");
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
    assert!(r.unwrap_err().contains("S.PcbLib"));
    assert_eq!(std::fs::read_to_string(out.join("S.PcbLib")).unwrap(), "edited");
}

/// The folder of the copies may come from anyone as a link to another: nothing is written there.
#[cfg(unix)]
#[test]
fn copies_are_not_written_through_a_linked_folder() {
    let b = Bench::new("review-linked");
    // With a listed library, whose copy has a list of its own.
    std::fs::write(b.altium().join("S.PcbLib"), "a library").unwrap();
    let t = std::fs::read_to_string(&b.prj).unwrap();
    std::fs::write(&b.prj, format!("{t}\r\n[Document60]\r\nDocumentPath=S.PcbLib\r\n")).unwrap();
    let mut s = b.open();
    let elsewhere = b.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let dir = b.cc().join("altium-originals");
    let _ = std::fs::remove_dir_all(&dir);
    std::os::unix::fs::symlink(&elsewhere, &dir).unwrap();
    s.run("sch.set_param", json!({"designator": "R1", "name": "Value", "value": "47k"})).unwrap();
    let _ = s.run("project.save", json!({}));
    let _ = export(&mut s, &b.root.join("out"), json!({}));
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
}

/// A project that lists a source and a generated output: only the source is copied, and an export
/// from the copy still has the entry of the output.
#[test]
fn generated_outputs_are_not_copied() {
    let b = Bench::new("review-generated");
    std::fs::create_dir_all(b.altium().join("Outputs")).unwrap();
    std::fs::write(b.altium().join("S.PcbLib"), "a library").unwrap();
    std::fs::write(b.altium().join("Outputs/board.gbr"), "a generated gerber").unwrap();
    let entries = "[Document60]\r\nDocumentPath=S.PcbLib\r\n[GeneratedDocument1]\r\nDocumentPath=Outputs\\board.gbr\r\n";
    let t = std::fs::read_to_string(&b.prj).unwrap();
    std::fs::write(&b.prj, format!("{t}\r\n{entries}")).unwrap();
    drop(b.open());
    let held: Vec<Vec<u8>> = copies(&b.cc()).keys().map(|n| {
        let mut out = vec![];
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(std::fs::File::open(b.cc().join("altium-originals").join(n)).unwrap()), &mut out).unwrap();
        out
    }).collect();
    assert!(held.contains(&b"a library".to_vec()));
    assert!(!held.iter().any(|h| h == b"a generated gerber"), "a generated output was copied");
    std::fs::rename(b.altium(), b.root.join("away")).unwrap();
    let mut s = b.elsewhere(&b.cc().join("L.ccprj"), "other");
    let r = export(&mut s, &b.root.join("out"), json!({})).unwrap();
    assert_eq!(r["started_from"], "copy", "{r}");
    assert!(std::fs::read_to_string(b.root.join("out/L.PrjPcb")).unwrap().contains(entries));
    assert!(!b.root.join("out/Outputs").exists());
}

/// A store that cannot take what others exported, as on a full disk, is said.
#[test]
fn records_that_cannot_be_kept_here_are_said() {
    let b = Bench::new("review-unkept");
    let mut s = b.with_via();
    export(&mut s, &b.root.join("out"), json!({})).unwrap();
    let project = b.cc().join("L.ccprj");
    let mut t = b.told(&project, "victim", &b.prj);
    // A folder is where the store of them is written.
    let store = t.project.altium.as_ref().unwrap().folder(&b.root.join("victim")).join("exports.json");
    std::fs::remove_file(&store).unwrap();
    std::fs::create_dir(&store).unwrap();
    let said = |r: &Value| r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("could not be kept on this computer"));
    let r = t.run("project.open", json!({"path": project})).unwrap();
    assert!(said(&r) && t.project.altium.is_some() && !t.project.sheets.is_empty(), "{r:#}");
    edit_sheet(&b.prj, "Main.SchDoc");
    let r = t.run("project.reload_altium", json!({"keep": false})).unwrap();
    assert!(said(&r), "{r:#}");
}
