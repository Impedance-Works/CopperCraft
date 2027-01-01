//! Records that name an object or a rule by number still name the same one after a delete (#957).
//! Hand-made files only.

use coppercraft_altium::ole::{Compound, Stream};
use coppercraft_altium::pcb::{Data, PcbDoc, PropRec, PropRecord, Record, RuleRecord, build};
use coppercraft_altium_import::{import, writeback::render};

/// A board with four tracks, two rules, a dimension on tracks 0 and 2, and the violations
/// (`RULEINDEX`, first track, second track) in both of Altium's forms.
fn board() -> Vec<u8> {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NAME", "Top Layer")]));
    for k in 0..4 {
        let mut t = build::track();
        t.set_x1(k * 1_000_000);
        t.set_x2(k * 1_000_000 + 500_000);
        t.set_width(100_000);
        doc.tracks_mut().push(t);
    }
    for (code, kind, id) in [(0u8, "Clearance", "AAAAAAAA"), (2, "Width", "BBBBBBBB")] {
        let mut raw = RuleRecord::from_pairs(&[("RULEKIND", kind), ("NAME", kind), ("UNIQUEID", id), ("SCOPE1EXPRESSION", "All"), ("SCOPE2EXPRESSION", "All"), ("ENABLED", "TRUE"), ("PRIORITY", "1"), ("GAP", "6mil")]).raw().to_vec();
        raw[0] = code;
        doc.rules_mut().push(RuleRecord::from_raw(raw));
    }
    let mut kv = vec![("DIMENSIONKIND".to_string(), "1".to_string()), ("REFERENCES_COUNT".into(), "2".into())];
    for (n, track) in [(0, "0"), (1, "2")] {
        kv.extend([("PRIM", track), ("OBJECTID", "4"), ("OBJECTSTRING", "Track"), ("POINTX", "5mil"), ("ANCHOR", "1")].map(|(k, v)| (format!("REFERENCE{n}{k}"), v.to_string())));
    }
    let mut dimension = PropRec::<2>::from_pairs(&kv).raw().to_vec();
    dimension[0] = 1;
    let marks = |kind: &str| -> Vec<u8> {
        let one = |[rule, a, b]: [&str; 3]| PropRecord::from_pairs(&[("RULEINDEX", rule), (&format!("PRIM1{kind}"), "Track"), ("PRIM1INDEX", a), (&format!("PRIM2{kind}"), "Track"), ("PRIM2INDEX", b)]).raw().to_vec();
        [["0", "1", "2"], ["1", "2", "3"], ["1", "0", "3"]].into_iter().flat_map(one).collect()
    };
    let mut c = doc.to_compound();
    for (name, data) in [("Dimensions6", dimension), ("TClearanceViolation", marks("ID")), ("WaivedViolations", marks("KIND"))] {
        c.storages.push(format!("/{name}"));
        c.streams.push(Stream { path: format!("/{name}/Data"), data });
    }
    PcbDoc::from_compound(c).to_bytes().unwrap()
}

/// The board written back after `edit`.
fn edited(name: &str, edit: impl FnOnce(&mut coppercraft_model::pcb::Board)) -> PcbDoc {
    let dir = std::env::temp_dir().join(format!("coppercraft-references-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("Board.PcbDoc");
    std::fs::write(&src, board()).unwrap();
    let mut p = import(&src).unwrap().project;
    edit(&mut p.boards[0]);
    let (files, _) = render(&p, &src).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    PcbDoc::from_bytes(&files[0].1).unwrap()
}

fn delete_track(b: &mut coppercraft_model::pcb::Board, k: u32) {
    b.items.retain(|i| !i.origin.as_ref().is_some_and(|o| o.stream == "Tracks6" && o.index == k));
}

/// (track, object number, object name, anchor) of each reference of the dimension.
fn references(doc: &PcbDoc) -> Vec<[String; 4]> {
    let Some(Data::Rules(r)) = doc.streams.get("Dimensions6") else { panic!("dimensions are not read") };
    assert_eq!((r.items.len(), r.items[0].prefix()), (1, &[1, 0][..]));
    (0..2).map(|n| ["PRIM", "OBJECTID", "OBJECTSTRING", "ANCHOR"].map(|k| r.items[0].get(&format!("REFERENCE{n}{k}")).unwrap())).collect()
}

/// [rule, first track, second track] of each violation, the same in both streams.
fn violations(doc: &PcbDoc) -> Vec<[i64; 3]> {
    let [a, b] = ["TClearanceViolation", "WaivedViolations"].map(|name| {
        let Some(Data::Props(r)) = doc.streams.get(name) else { panic!("no {name}") };
        r.items.iter().map(|p| ["RULEINDEX", "PRIM1INDEX", "PRIM2INDEX"].map(|k| p.get_i64(k).unwrap())).collect::<Vec<_>>()
    });
    assert_eq!(a, b);
    a
}

fn on(track: &str) -> [String; 4] {
    [track, "4", "Track", "1"].map(String::from)
}

#[test]
fn numbers_follow_a_deleted_track() {
    let doc = edited("track1", |b| delete_track(b, 1));
    assert_eq!(references(&doc), [on("0"), on("1")]);
    assert_eq!(violations(&doc), [[1, 1, 2], [1, 0, 2]], "the violation of the deleted track goes with it");
}

#[test]
fn a_dimension_lets_go_of_a_deleted_track() {
    let doc = edited("track0", |b| delete_track(b, 0));
    assert_eq!(references(&doc), [["-1", "-1", "NoObject", "-1"].map(String::from), on("1")]);
    assert_eq!(violations(&doc), [[0, 0, 1], [1, 1, 2]]);
}

#[test]
fn violations_follow_a_deleted_rule() {
    let doc = edited("rule", |b| b.rules.retain(|r| r.unique_id() != "AAAAAAAA"));
    assert_eq!(references(&doc), [on("0"), on("2")]);
    assert_eq!(violations(&doc), [[0, 2, 3], [0, 0, 3]]);
}

/// The track each reference by number in the file is to, in file order.
fn tracks_named(doc: &PcbDoc) -> Vec<Vec<u8>> {
    let mut out = vec![];
    let mut add = |object: Option<String>, k: Option<i64>| {
        if object.as_deref() == Some("Track") {
            out.push(doc.tracks()[k.unwrap() as usize].raw().to_vec());
        }
    };
    for (name, data) in &doc.streams {
        match data {
            Data::Rules(r) if name == "Dimensions6" => r.items.iter().for_each(|r| (0..9).for_each(|n| add(r.get(&format!("REFERENCE{n}OBJECTSTRING")), r.get_i64(&format!("REFERENCE{n}PRIM"))))),
            Data::Props(r) if name.contains("Viol") => {
                for (r, n) in r.items.iter().flat_map(|r| [(r, 1), (r, 2)]) {
                    add(r.get(&format!("PRIM{n}ID")).or_else(|| r.get(&format!("PRIM{n}KIND"))), r.get_i64(&format!("PRIM{n}INDEX")));
                }
            }
            _ => {}
        }
    }
    out
}

/// `file` in the project's folder or one below it.
fn original(dir: &std::path::Path, file: &str) -> std::path::PathBuf {
    let below = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir());
    let found = std::iter::once(dir.to_path_buf()).chain(below).map(|d| d.join(file)).find(|p| p.is_file());
    found.expect("the board file is not in the project's folder")
}

/// On real boards: with the first free track that nothing names deleted, every number is still of
/// the track it was.
#[test]
fn corpus_numbers_name_the_same_tracks_after_a_delete() {
    let files = coppercraft_altium::corpus_files(&["PrjPcb"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_numbers_name_the_same_tracks_after_a_delete", "COPPERCRAFT_CORPUS");
        return;
    }
    for prj in files {
        let mut p = import(&prj).unwrap().project;
        let Some(b) = p.boards.first_mut() else { continue };
        let read = |files: &[(String, Vec<u8>)], file: &str| PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(file)).unwrap().1).unwrap();
        let file = b.file.clone();
        let was = PcbDoc::read(&original(prj.parent().unwrap(), &file)).unwrap();
        let named = tracks_named(&was);
        let free = |i: &coppercraft_model::pcb::Item| i.origin.as_ref().filter(|o| o.stream == "Tracks6" && !named.iter().any(|t| t == was.tracks()[o.index as usize].raw())).map(|o| o.index);
        let Some(k) = b.items.iter().filter_map(|i| free(i)).min() else { continue };
        delete_track(b, k);
        let now = read(&render(&p, &prj).unwrap().0, &file);
        assert_eq!(now.tracks().len() + 1, was.tracks().len());
        assert!(tracks_named(&now) == named, "a number is of another track");
        println!("{} references to tracks kept", named.len());
    }
}

/// The dimensions that cannot be read are said once, by kind and layer.
#[test]
fn dimensions_left_out_are_said_by_kind_and_layer() {
    let said = |name: &str, records: &[(&str, &str)]| {
        let mut c = PcbDoc::from_bytes(&board()).unwrap().to_compound();
        let data = records.iter().flat_map(|(kind, layer)| {
            let mut raw = PropRec::<2>::from_pairs(&[("LAYER", *layer), ("DIMENSIONKIND", *kind)]).raw().to_vec();
            raw[0] = kind.parse().unwrap();
            raw
        });
        c.streams.iter_mut().find(|s| s.path == "/Dimensions6/Data").unwrap().data = data.collect();
        let src = std::env::temp_dir().join(format!("coppercraft-measured-{}-{name}.PcbDoc", std::process::id()));
        std::fs::write(&src, PcbDoc::from_compound(c).to_bytes().unwrap()).unwrap();
        let warnings = import(&src).unwrap().warnings;
        std::fs::remove_file(&src).ok();
        let kept = "An Altium export that starts from the Altium originals, into another folder, keeps ";
        assert!(warnings.iter().filter(|w| w.contains("dimension")).all(|w| w.ends_with(&format!("{kept}{}", if records.len() == 1 { "it" } else { "them" }))), "{warnings:?}");
        warnings.into_iter().filter(|w| w.contains("dimension")).map(|w| w.split_once(": ").unwrap().1.split_once(", so Gerbers").unwrap().0.to_string()).collect::<Vec<_>>()
    };
    assert_eq!(said("none", &[]), [""; 0]);
    assert_eq!(said("one", &[("2", "MECHANICAL5")]), ["1 dimension was not imported (1 of kind 2, on Mechanical 5)"]);
    assert_eq!(said("two", &[("7", "MECHANICAL5"); 2]), ["2 dimensions were not imported (2 of kind 7, on Mechanical 5)"]);
    assert_eq!(said("kinds", &[("5", "MECHANICAL15"), ("8", "MECHANICAL1")]), ["2 dimensions were not imported (1 of kind 5, on Mechanical 15; 1 of kind 8, on Mechanical 1)"]);
}
