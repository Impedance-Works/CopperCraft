//! A project imported from Altium exports the same files when all that is left is the project's
//! folder, with and without edits. On the corpus; prints counts, sizes and times only.

use coppercraft_altium::corpus_files;
use coppercraft_altium::ole::Compound;
use coppercraft_engine::Session;
use coppercraft_model::pcb::Kind;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn size(dir: &Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| if e.path().is_dir() { size(&e.path()) } else { e.metadata().unwrap().len() }).sum()
}

/// Run a command and add what it was and how long it took to `times`.
fn timed(s: &mut Session, times: &mut Vec<String>, what: &str, id: &str, params: Value) -> Value {
    let t = Instant::now();
    let r = s.run(id, params).unwrap();
    times.push(format!("{what} {} ms", t.elapsed().as_millis()));
    r
}

fn open(root: &Path, store: &str) -> Session {
    let mut s = coppercraft_engine::session();
    s.altium_originals = Some(root.join(store));
    s.run("project.open", json!({"path": root.join("cc/P.ccprj")})).unwrap();
    s
}

/// A track to the side, a part turned over and a new via, where the design has a board for them.
fn edit(s: &mut Session) {
    if s.project.boards.is_empty() {
        return;
    }
    let b = &mut s.project.boards[0];
    if let Some(Kind::Track { a, b, .. }) = b.items.iter_mut().map(|i| &mut i.kind).find(|k| matches!(k, Kind::Track { .. })) {
        (a.x, b.x) = (a.x + 100_000, b.x + 100_000);
    }
    if let Some(c) = b.components.iter_mut().find(|c| !c.locked) {
        c.placement.mirror = !c.placement.mirror;
    }
    s.run("pcb.place.via", json!({"board": 0, "at": ["3mm", "3mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
}

/// The files of two exports: whether each is the same to the byte, or holds the same. A file has
/// the time in it where a storage was added.
fn same(files: &Value, a: &Path, b: &Path, to_the_byte: bool) -> usize {
    let files: Vec<&str> = files.as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
    for f in &files {
        let (x, y) = (std::fs::read(a.join(f)).unwrap(), std::fs::read(b.join(f)).unwrap());
        let alike = x == y || !to_the_byte && Compound::from_bytes(&x).is_ok_and(|x| x == Compound::from_bytes(&y).unwrap());
        assert!(alike, "an export without the originals is another");
    }
    files.len()
}

/// The projects of the corpus: in its folder, and in those directly in it, as public designs have
/// files of one name.
fn projects() -> Vec<PathBuf> {
    let mut all = corpus_files(&["PrjPcb"]);
    for d in coppercraft_altium::corpus_dir().iter().flat_map(std::fs::read_dir).flatten().flatten().filter(|d| d.path().is_dir()) {
        let files = std::fs::read_dir(d.path()).into_iter().flatten().flatten().map(|f| f.path());
        all.extend(files.filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("PrjPcb"))));
    }
    all.sort();
    all
}

#[test]
fn the_project_alone_exports_the_same_on_the_corpus() {
    let mut sources = projects();
    if sources.is_empty() {
        sources = corpus_files(&["pcbdoc"]);
    }
    let root = std::env::temp_dir().join(format!("cc-kept-copies-{}", std::process::id()));
    for source in sources {
        let _ = std::fs::remove_dir_all(&root);
        let mut s = coppercraft_engine::session();
        s.altium_originals = Some(root.join("first"));
        s.run("project.import_altium", json!({"path": source})).unwrap();
        // Copied to a place where they can be taken away.
        let link = s.project.altium.clone().unwrap();
        let theirs = root.join("altium/in/in").join(source.file_name().unwrap());
        let others = coppercraft_altium_import::kept::others::now(&link, &source);
        for f in link.files.keys().chain(others.iter().filter(|(_, hash)| !hash.is_empty()).map(|(f, _)| f)) {
            let to = theirs.with_file_name("").join(f);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(source.with_file_name("").join(f), to).unwrap();
        }
        let (mut times, cc) = (vec![], root.join("cc"));
        timed(&mut s, &mut times, "import", "project.import_altium", json!({"path": theirs}));
        let r = timed(&mut s, &mut times, "first save", "project.save", json!({"path": cc.join("P.ccprj")}));
        assert_eq!(r["warnings"], json!([]));
        timed(&mut s, &mut times, "next save", "project.save", json!({}));
        let mut s = coppercraft_engine::session();
        s.altium_originals = Some(root.join("with"));
        timed(&mut s, &mut times, "open", "project.open", json!({"path": cc.join("P.ccprj")}));
        s.run("project.find_altium", json!({"source": theirs})).unwrap();
        let was = timed(&mut s, &mut times, "export", "export.altium", json!({"dir": root.join("a")}));
        edit(&mut s);
        let edited = s.run("export.altium", json!({"dir": root.join("b")})).unwrap();
        assert!(was["started_from"] == "originals" && edited["started_from"] == "originals");
        assert!(others.iter().all(|(f, hash)| root.join("a").join(f).is_file() != hash.is_empty()), "an export left out a listed file");
        let (all, copies) = (size(&cc), size(&cc.join("altium-originals")));
        println!("kept: {}; the project {} KB, its copies {} KB of {} KB", times.join(", "), (all - copies) / 1000, copies / 1000, size(&root.join("altium")) / 1000);

        std::fs::remove_dir_all(root.join("altium")).unwrap();
        times.clear();
        let mut s = open(&root, "other");
        let r = timed(&mut s, &mut times, "export", "export.altium", json!({"dir": root.join("c")}));
        assert!(from_the_copy(&r, &was) == was, "the export says something else");
        let n = same(&r["files"], &root.join("a"), &root.join("c"), true);
        let mut s = open(&root, "third");
        edit(&mut s);
        let r = s.run("export.altium", json!({"dir": root.join("d")})).unwrap();
        assert!(from_the_copy(&r, &edited) == edited, "the export says something else");
        same(&r["files"], &root.join("b"), &root.join("d"), false);
        println!("kept: from the copies {}; {n} files the same, also with edits", times.join(", "));
    }
    let _ = std::fs::remove_dir_all(PathBuf::from(&root));
}

/// `r` as an export from the originals into the folder of `other` says it.
fn from_the_copy(r: &Value, other: &Value) -> Value {
    let mut r = r.clone();
    r["started_from"] = json!("originals");
    r["dir"] = other["dir"].clone();
    r
}
