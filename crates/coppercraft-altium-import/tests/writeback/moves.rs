//! A moved track changes only its record, and writes that would damage a board are refused.

use super::*;

#[test]
fn a_board_from_an_older_import_is_refused_and_nothing_written() {
    let dir = scratch("old-board");
    let (source, out) = (dir.join("Main.PcbDoc"), dir.join("out"));
    synthetic(&source);
    let mut p = coppercraft_altium_import::import(&source).unwrap().project;
    assert!(coppercraft_altium_import::writeback::render(&p, &source).is_ok());
    // Saved and opened again it is still current.
    coppercraft_model::file::save(&p, &dir.join("Main.ccprj")).unwrap();
    let saved = coppercraft_model::file::open(&dir.join("Main.ccprj")).unwrap();
    coppercraft_altium_import::writeback::render(&saved, &source).unwrap();
    p.boards[0].imported = 0;
    let err = coppercraft_altium_import::writeback::export(&p, &source, &out).unwrap_err().to_string();
    assert!(err.contains("Mechanical 15 and 16") && err.contains("import it again first"), "{err}");
    assert!(!out.exists(), "nothing was written");
}

/// Write-back keeps the original's layer stack, so with another copper layer count the copper
/// would land on the wrong Altium layer: refused, and writing new files instead works (R123).
#[test]
fn a_changed_copper_layer_count_is_refused_over_the_original() {
    use coppercraft_model::pcb::{Layer, StackKind};
    for (was, now) in [(4usize, 2usize), (2, 4)] {
        let dir = scratch(&format!("layers-{was}-{now}"));
        let src = dir.join("Board.PcbDoc");
        synthetic(&src);
        let mut doc = PcbDoc::read(&src).unwrap();
        let chain: &[(u8, u8)] = if was == 2 { &[(1, 32), (32, 0)] } else { &[(1, 2), (2, 3), (3, 32), (32, 0)] };
        let kv: Vec<(String, String)> = chain.iter().map(|&(id, next)| (format!("LAYER{id}NEXT"), next.to_string())).collect();
        let kv: Vec<(&str, String)> = kv.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        doc.board_records_mut()[0] = PropRecord::from_pairs(&kv);
        doc.to_compound().write(&src).unwrap();
        let mut p = coppercraft_altium_import::import(&src).unwrap().project;
        assert_eq!(p.boards[0].stack.copper_count(), was);
        // Unchanged, it still writes back byte for byte.
        coppercraft_altium_import::writeback::export(&p, &src, &dir.join("same")).unwrap();
        assert!(std::fs::read(dir.join("same/Board.PcbDoc")).unwrap() == std::fs::read(&src).unwrap());

        // The stack as pcb.stackup leaves it, with a track on the new bottom layer.
        let b = &mut p.boards[0];
        let cu = |i: usize| b.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal)).nth(i).unwrap().clone();
        let (top, bottom) = (cu(0), cu(was - 1));
        let mut layers = vec![top.clone()];
        layers.extend((1..now - 1).map(|i| coppercraft_model::pcb::StackLayer { layer: Some(Layer::Copper(i as u8)), name: format!("Mid-Layer {i}"), ..top.clone() }));
        layers.push(coppercraft_model::pcb::StackLayer { layer: Some(Layer::Copper(now as u8 - 1)), ..bottom });
        b.stack.layers = layers;
        let t = Item { id: coppercraft_model::Id(9_999_999), origin: None, net: None, kind: Kind::Track { layer: Layer::Copper(now as u8 - 1), a: pt(0, 0), b: pt(DX, DX), width: DX } };
        b.items.push(t.into());
        let out = dir.join("changed");
        let e = coppercraft_altium_import::writeback::export(&p, &src, &out).expect_err("refused").to_string();
        assert!(e.contains(&format!("board Board has {now} copper layers")) && e.contains(&format!("has {was}")) && e.contains("export.altium with \"new_files\": true"), "{e}");
        assert!(!out.exists(), "nothing was written");

        // The way out the message gives.
        coppercraft_altium_import::writeback::export_new(&p, &dir.join("new")).unwrap();
        let pcb = std::fs::read_dir(dir.join("new")).unwrap().map(|f| f.unwrap().path()).find(|f| f.extension().is_some_and(|x| x == "PcbDoc")).unwrap();
        let back = coppercraft_altium_import::import(&pcb).unwrap().project;
        assert_eq!(back.boards[0].stack.copper_count(), now);
        let bottom = Layer::Copper(now as u8 - 1);
        assert!(back.boards[0].items.iter().any(|i| matches!(i.kind, Kind::Track { layer, .. } if layer == bottom)), "bottom copper stays on the bottom");
        std::fs::remove_dir_all(dir).ok();
    }
}

#[test]
fn synthetic_track_move_round_trips() {
    let dir = scratch("synthetic");
    let src = dir.join("in").join("Board.PcbDoc");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    synthetic(&src);
    let orig = std::fs::read(&src).unwrap();

    let mut imp = coppercraft_altium_import::import(&src).unwrap();
    // no edit: byte-identical
    let r = coppercraft_altium_import::writeback::export(&imp.project, &src, &dir.join("same")).unwrap();
    assert_eq!(r.files, vec!["Board.PcbDoc"]);
    assert!(r.changed.is_empty() && r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(std::fs::read(dir.join("same/Board.PcbDoc")).unwrap() == orig);

    // move one track
    let (it, k) = free_track(&mut imp.project.boards[0].items);
    shift(it);
    let r = coppercraft_altium_import::writeback::export(&imp.project, &src, &dir.join("edit")).unwrap();
    assert_eq!(r.changed.get("Tracks6"), Some(&1));
    only_track_moved(&orig, &std::fs::read(dir.join("edit/Board.PcbDoc")).unwrap(), k as usize);

    // net change and a new track
    let b = &mut imp.project.boards[0];
    let t = b.items.iter_mut().find(|i| i.origin.as_ref().is_some_and(|o| o.index == 1)).unwrap();
    t.net = Some(coppercraft_model::pcb::NetId(0));
    let new = Item { id: coppercraft_model::Id(9_999_999), origin: None, net: Some(coppercraft_model::pcb::NetId(1)), kind: Kind::Track { layer: coppercraft_model::pcb::Layer::Copper(0), a: pt(0, 0), b: pt(DX, DX), width: DX } };
    b.items.push(new.into());
    let r = coppercraft_altium_import::writeback::export(&imp.project, &src, &dir.join("add")).unwrap();
    assert_eq!(r.added.get("Tracks6"), Some(&1), "{:?}", r.warnings);
    let back = PcbDoc::read(&dir.join("add/Board.PcbDoc")).unwrap();
    assert_eq!(back.tracks().len(), 4);
    assert_eq!(back.compound.stream("/Tracks6/Header"), Some(&4u32.to_le_bytes()[..]));
    use coppercraft_altium::pcb::Primitive;
    assert_eq!(back.tracks()[1].net(), Some(0));
    let n = &back.tracks()[3];
    assert_eq!((n.x1(), n.y1(), n.x2(), n.y2(), n.width(), n.net(), n.component()), (0, 0, DU, DU, DU, Some(1), None));
    let ids = infos(&back);
    assert_eq!((ids.len(), ids[3].1), (4, 3), "the new track got a unique id entry");
    assert!(ids[..3].iter().all(|(_, _, u)| *u != ids[3].2));

    // delete the first track: the others close up and their unique ids follow
    let b = &mut imp.project.boards[0];
    b.items.retain(|i| !i.origin.as_ref().is_some_and(|o| o.stream == "Tracks6" && o.index == 0));
    let r = coppercraft_altium_import::writeback::export(&imp.project, &src, &dir.join("del")).unwrap();
    assert_eq!(r.deleted.get("Tracks6"), Some(&1), "{:?}", r.warnings);
    let back = PcbDoc::read(&dir.join("del/Board.PcbDoc")).unwrap();
    let before = PcbDoc::from_bytes(&orig).unwrap();
    assert_eq!(back.tracks().len(), 3);
    assert_eq!(back.compound.stream("/Tracks6/Header"), Some(&3u32.to_le_bytes()[..]));
    assert_eq!(back.tracks()[1].raw(), before.tracks()[2].raw(), "the third track closed up unchanged");
    let got = infos(&back);
    assert_eq!(got[..2], [("Track".to_string(), 0, "ID1".to_string()), ("Track".to_string(), 1, "ID2".to_string())]);
    // the new track (now record 2) has a fresh unique id of its own
    assert_eq!((got.len(), got[2].0.as_str(), got[2].1), (3, "Track", 2));
    assert!(got[2].2.len() == 8 && got[2].2.bytes().all(|c| c.is_ascii_uppercase()));
    assert_eq!(back.compound.stream("/UniqueIDPrimitiveInformation/Header"), Some(&3u32.to_le_bytes()[..]));

    // writing over the originals is refused
    assert!(coppercraft_altium_import::writeback::export(&imp.project, &src, &dir.join("in")).is_err());
    std::fs::remove_dir_all(dir).ok();
}

/// The ultimate test: import a local test project, move one track, export, and the board differs
/// from the original in that track's record alone. With no edit every file is byte-identical.
/// Runs in memory so no copy of its files is written anywhere.
#[test]
fn corpus_track_move_round_trips() {
    let Some(prj) = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().next() else {
        coppercraft_skips::skip("corpus_track_move_round_trips", "COPPERCRAFT_CORPUS");
        return;
    };
    let src_dir = prj.parent().unwrap().to_path_buf();
    let mut imp = coppercraft_altium_import::import(&prj).unwrap();

    let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &prj).unwrap();
    assert!(r.changed.is_empty() && r.added.is_empty(), "nothing edited, nothing changed");
    assert!(files.iter().any(|(f, _)| f.to_ascii_lowercase().ends_with(".pcbdoc")));
    for (f, bytes) in &files {
        assert!(std::fs::read(src_dir.join(f)).unwrap() == *bytes, "an unedited file changed");
    }
    println!("unedited export: {} files byte-identical", files.len());

    let bi = imp.project.boards.iter().position(|b| b.items.iter().any(|i| matches!(i.kind, Kind::Track { .. }) && i.origin.is_some())).expect("a board with free tracks");
    let file = imp.project.boards[bi].file.clone();
    let (it, k) = free_track(&mut imp.project.boards[bi].items);
    shift(it);
    let (files, r) = coppercraft_altium_import::writeback::render(&imp.project, &prj).unwrap();
    assert_eq!(r.changed.get("Tracks6"), Some(&1));
    assert_eq!(r.changed.len(), 1);
    // A pour the track borders is named for repouring.
    assert!(r.added.is_empty() && r.warnings.iter().all(|w| w.contains("no longer suits")), "{} warnings", r.warnings.len());
    let mut edited = 0;
    for (f, bytes) in &files {
        let orig = std::fs::read(src_dir.join(f)).unwrap();
        if f.rsplit('/').next() == Some(file.as_str()) {
            only_track_moved(&orig, bytes, k as usize);
            edited += 1;
        } else {
            assert!(orig == *bytes, "a file that was not edited changed");
        }
    }
    assert_eq!(edited, 1);
    println!("edited export: 1 Tracks6 record changed, {} other files byte-identical", files.len() - 1);
}

/// The same on every board: each PcbDoc of the project in turn, and each corpus PcbDoc opened on
/// its own, moves one track and differs from the original in that record alone; every other
/// stream and file is byte-identical.
#[test]
fn corpus_track_move_on_every_board() {
    let sources: Vec<PathBuf> = coppercraft_altium::corpus_files(&["PrjPcb"]).into_iter().take(1).chain(coppercraft_altium::corpus_files(&["PcbDoc"])).collect();
    if sources.is_empty() {
        coppercraft_skips::skip("corpus_track_move_on_every_board", "COPPERCRAFT_CORPUS");
        return;
    }
    let mut boards = 0;
    for src in &sources {
        let src_dir = src.parent().unwrap();
        let imp = coppercraft_altium_import::import(src).unwrap();
        for bi in 0..imp.project.boards.len() {
            if !imp.project.boards[bi].items.iter().any(|i| matches!(i.kind, Kind::Track { .. }) && i.origin.as_ref().is_some_and(|o| o.stream == "Tracks6")) {
                continue;
            }
            let mut p = imp.project.clone();
            let file = p.boards[bi].file.clone();
            let (it, k) = free_track(&mut p.boards[bi].items);
            shift(it);
            let (files, r) = coppercraft_altium_import::writeback::render(&p, src).unwrap();
            assert_eq!((r.changed.get("Tracks6"), r.changed.len()), (Some(&1), 1), "board {bi}: only Tracks6 changed");
            assert!(r.added.is_empty() && r.deleted.is_empty() && r.warnings.iter().all(|w| w.contains("no longer suits")), "board {bi}: {} warnings", r.warnings.len());
            let mut edited = 0;
            for (f, bytes) in &files {
                let orig = std::fs::read(src_dir.join(f)).unwrap();
                if f.rsplit('/').next() == Some(file.as_str()) {
                    only_track_moved(&orig, bytes, k as usize);
                    edited += 1;
                } else {
                    assert!(orig == *bytes, "board {bi}: a file that was not edited changed");
                }
            }
            assert_eq!(edited, 1);
            boards += 1;
        }
    }
    println!("track moved on {boards} boards from {} sources: one record changed each, all else byte-identical", sources.len());
}
