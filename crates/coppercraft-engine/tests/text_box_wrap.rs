//! Text imported from Altium with a box draws wrapped in every output, while the design, files and
//! Altium exports keep the words and box as Altium stores them.

use coppercraft_engine::Session;
use coppercraft_model::geom::Rect;
use coppercraft_model::pcb::{Board, Kind, Text, TextBox};
use coppercraft_shapes::Place;
use serde_json::json;

fn board() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "30mm"]})).unwrap();
    s
}

fn rect_of(points: impl Iterator<Item = coppercraft_model::geom::Point>) -> Rect {
    points.collect()
}

#[test]
fn boxed_text_wraps_in_outputs_and_keeps_its_words_and_box_in_altium() {
    let tmp = tempfile::tempdir().unwrap();
    let words = "ALPHA BETA GAMMA";
    let height = 1_000_000;
    let width = coppercraft_altium_import::on_grid(coppercraft_model::stroke_font::width_spaced(words, height, false) / 2);
    let box_height = coppercraft_altium_import::on_grid(10_000_000);
    let boxed = TextBox { width, height: box_height, justify: 3 };
    let mut s = board();
    for layer in ["mechanical1", "top_silk"] {
        s.run("pcb.place.text", json!({"board": 0, "at": ["5mm", "10mm"], "text": words, "layer": layer, "height": "1mm"})).unwrap();
    }
    for item in s.project.boards[0].items.iter_mut() {
        if let Kind::Text(t) = &mut item.kind {
            t.text_box = Some(boxed);
        }
    }
    let board_now = &*s.project.boards[0];
    let mech = match &board_now.items[0].kind { Kind::Text(t) => t.clone(), _ => panic!("no mech text") };
    let silk = match &board_now.items[1].kind { Kind::Text(t) => t.clone(), _ => panic!("no silk text") };
    assert_eq!((mech.text.as_str(), mech.text_box), (words, Some(boxed)));

    // On screen and in the rule check, the lines wrap to the box width and stack above `at`.
    let plain = Text { text_box: None, ..mech.clone() };
    let plain_rect = rect_of(coppercraft_shapes::font::board_text(&plain).into_iter().flat_map(|(a, b)| [a, b]));
    let wrapped_rect = rect_of(coppercraft_shapes::font::board_text(&mech).into_iter().flat_map(|(a, b)| [a, b]));
    assert!(wrapped_rect.width() < plain_rect.width() && wrapped_rect.height() > plain_rect.height(), "{wrapped_rect:?} vs {plain_rect:?}");
    let drc_plain = rect_of(coppercraft_drc::text_box(&plain, Place::FREE).unwrap().into_iter());
    let drc_wrapped = rect_of(coppercraft_drc::text_box(&mech, Place::FREE).unwrap().into_iter());
    assert!(drc_wrapped.width() < drc_plain.width() && drc_wrapped.height() > drc_plain.height(), "{drc_wrapped:?} vs {drc_plain:?}");

    // Gerber: the Mechanical 1 plot has the wrapped text's bounds.
    let opts = coppercraft_gerber::Options::default();
    let gerber_rect = |b: &Board| {
        let c = coppercraft_gerber::collect(b, &opts);
        rect_of(c.mech.get(&1).into_iter().flatten().flat_map(|p| match p {
            coppercraft_gerber::Prim::Draw(a, b, _) => vec![*a, *b],
            _ => vec![],
        }))
    };
    let mut plain_board = s.project.boards[0].clone();
    for item in plain_board.items.iter_mut() {
        if let Kind::Text(t) = &mut item.kind {
            t.text_box = None;
        }
    }
    let (found, was) = (gerber_rect(&s.project.boards[0]), gerber_rect(&plain_board));
    assert!(found.width() < was.width() && found.height() > was.height(), "{found:?} vs {was:?}");

    // The rule check: the wrapped text stays clear of a pad the one-line text would touch.
    let silk_plain = Text { text_box: None, ..silk.clone() };
    let wrapped_silk = rect_of(coppercraft_shapes::font::board_text(&silk).into_iter().flat_map(|(a, b)| [a, b]));
    let one_line = rect_of(coppercraft_shapes::font::board_text(&silk_plain).into_iter().flat_map(|(a, b)| [a, b]));
    let pad_x = (wrapped_silk.max.x + one_line.max.x) / 2;
    let pad_y = silk.at.y + height / 2;
    s.run("pcb.place.pad", json!({"board": 0, "at": [pad_x, pad_y], "size": ["0.4mm", "0.4mm"], "shape": "rect", "name": "1"})).unwrap();
    let silk_to_mask = |b: &Board| coppercraft_drc::check(b).into_iter().filter(|v| matches!(v.kind, coppercraft_drc::Kind::SilkToSolderMask)).count();
    assert_eq!(silk_to_mask(&s.project.boards[0]), 0, "wrapped text reaches the pad");
    let mut unwrapped = s.project.boards[0].clone();
    if let Kind::Text(t) = &mut unwrapped.items[1].kind {
        t.text_box = None;
    }
    assert_eq!(silk_to_mask(&unwrapped), 1, "the one-line text misses the pad");

    // PDF: the fabrication drawing writes each wrapped line, not the whole typed string.
    let pdf_path = tmp.path().join("fab.pdf");
    s.run("export.pdf.fab_drawing", json!({"board": 0, "path": pdf_path})).unwrap();
    let pdf = coppercraft_render::pdf::text(&std::fs::read(&pdf_path).unwrap());
    let lines: Vec<String> = coppercraft_shapes::font::text_lines(&mech).into_iter().map(|(line, _)| line).collect();
    assert!(lines.len() > 1, "{lines:?}");
    for line in &lines {
        assert!(pdf.contains(&format!("({line}) Tj")), "PDF has no line {line:?}");
    }
    assert!(!pdf.contains(&format!("({words}) Tj")), "PDF drew the unwrapped words");

    // Altium export and import keep the typed words and the box.
    s.run("export.altium", json!({"dir": tmp.path().join("altium")})).unwrap();
    let prj = std::fs::read_dir(tmp.path().join("altium")).unwrap().map(|e| e.unwrap().path()).find(|p| p.extension().is_some_and(|e| e == "PrjPcb")).unwrap();
    let mut back = coppercraft_engine::session();
    back.run("project.import_altium", json!({"path": prj})).unwrap();
    let kept: Vec<&Text> = back.project.boards[0].items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some(t) } else { None }).collect();
    assert_eq!(kept.len(), 2);
    assert!(kept.iter().all(|t| t.text == words && t.text_box == Some(boxed)), "{kept:?}");
}
