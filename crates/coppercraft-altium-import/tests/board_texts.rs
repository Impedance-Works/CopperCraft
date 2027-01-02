//! The texts of a board written without an Altium original: one designator for each part and all its
//! other texts (#1060), special strings and long texts (#1062). Hand-made boards, and the corpus
//! when there is one.

use coppercraft_altium::pcb::{PcbDoc, Primitive, nm_to_units};
use coppercraft_altium_import::{board_read_otherwise, import, writeback::render_new};
use coppercraft_model::geom::{BoardPlacement, Point, pt};
use coppercraft_model::pcb::{Board, Component, Footprint, Item, Kind, Layer, Text, TextBox, TextFont};
use coppercraft_model::{Id, Origin, Param, Project};
use std::collections::BTreeMap;

const ASSEMBLY: Layer = Layer::Mechanical(13);

fn text(id: u64, layer: Layer, text: &str) -> Item {
    let text = Text { layer, at: pt(id as i64 * 1_000_000, 0), text: text.into(), height: 1_016_000, width: None, stroke: 127_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
    Item { id: Id(id), origin: None, net: None, kind: Kind::Text(text) }
}

/// An item as the import reads it from an Altium board.
fn from_altium(mut it: Item) -> Item {
    it.origin = Some(Origin { file: "Old.PcbDoc".into(), stream: "Texts6".into(), index: it.id.0 as u32 });
    it
}

fn part(id: u64, designator: &str, comment: &str, items: Vec<Item>) -> Component {
    Component {
        id: Id(id),
        origin: None,
        designator: designator.into(),
        placement: BoardPlacement { at: Point::ZERO, rotation: 0.0, mirror: false },
        footprint: Footprint { name: "F".into(), items, ..Default::default() },
        params: vec![Param { name: "Comment".into(), value: comment.into() }],
        unique_id: String::new(),
        locked: false,
        part: String::new(),
    }
}

fn project(parts: Vec<Component>, items: Vec<Item>) -> Project {
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    b.components.extend(parts.into_iter().map(Into::into));
    b.items.extend(items.into_iter().map(Into::into));
    let mut p = Project::new("P");
    p.boards.push(b.into());
    p
}

/// The first board of `p` in a new Altium file, and that file imported.
fn there_and_back(name: &str, p: &Project) -> (PcbDoc, Project) {
    let (files, _) = render_new(p).unwrap();
    let doc = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    doc.write(&dir.path().join("B.PcbDoc")).unwrap();
    let back = import(&dir.path().join("B.PcbDoc")).unwrap().project;
    (doc, back)
}

/// How often each text is on a board: of which part, on which layer, and what it says.
fn texts(b: &Board) -> BTreeMap<(String, String, String), usize> {
    let mut out = BTreeMap::new();
    let parts = b.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| (c.designator.as_str(), i)));
    for (of, it) in parts.chain(b.items.iter().map(|i| ("", &**i))) {
        if let Kind::Text(t) = &it.kind {
            *out.entry((of.to_string(), format!("{:?}", t.layer), t.text.clone())).or_default() += 1;
        }
    }
    out
}

#[test]
fn a_part_has_one_designator_and_keeps_its_other_texts() {
    let special = |id, layer| text(id, layer, ".Designator");
    let p = project(
        vec![
            // Made here: the overlay has the designator, and the assembly layer shows it too.
            part(1, "R1", "10k", vec![special(11, ASSEMBLY), special(12, Layer::TopOverlay), special(13, ASSEMBLY)]),
            // From Altium: the designator, and a special string on the assembly layer.
            part(2, "R2", "10k", vec![from_altium(special(21, ASSEMBLY)), from_altium(text(22, Layer::TopOverlay, "R2")), from_altium(text(23, ASSEMBLY, "10k"))]),
            // From Altium with its designator hidden, so the import has none.
            part(3, "R3", "10k", vec![from_altium(special(31, ASSEMBLY)), from_altium(special(32, Layer::TopOverlay)), text(33, ASSEMBLY, ".Comment")]),
            // A test point whose comment is its name.
            part(4, "TP1", "TP1", vec![text(41, Layer::TopOverlay, "TP1")]),
        ],
        vec![],
    );
    let (doc, back) = there_and_back("parts", &p);
    // Bytes 40 and 41 mark a part's comment and designator.
    let flagged = |k: u16, at: usize| doc.texts().iter().filter(|t| t.component() == Some(k) && t.prim().sub(0)[at] == 1).count();
    assert!((0..4).all(|k| flagged(k, 41) == 1 && flagged(k, 40) == 1), "each part has one designator and one comment");
    let on = |key: &str| doc.components().iter().map(|c| c.get_bool(key).unwrap()).collect::<Vec<_>>();
    assert_eq!(on("NAMEON"), [true, true, false, true]);
    assert_eq!(on("COMMENTON"), [false, true, false, false]);

    // A special string such as .Designator stays as it was typed.
    assert_eq!(texts(&back.boards[0]), texts(&p.boards[0]));
    assert!(back.boards[0].components.iter().zip(&p.boards[0].components).all(|(a, b)| a.params.iter().any(|x| x.name == "Comment") && a.designator == b.designator));
}

/// Byte 225 says that the layer id and the wide copy of the text count. Altium's own texts have it.
#[test]
fn special_strings_and_long_texts_are_marked_as_altium_does() {
    let long = "A note of more than 255 letters. ".repeat(20);
    let p = project(vec![], vec![text(1, ASSEMBLY, ".Project_Title"), text(2, Layer::TopOverlay, &long)]);
    let (doc, back) = there_and_back("special", &p);
    for t in doc.texts() {
        let m = t.prim().sub(0);
        assert_eq!((m[225], &m[226..230], m[132]), (1, &t.layer().v7_id().unwrap().to_le_bytes()[..], 3));
    }
    assert_eq!(texts(&back.boards[0]), texts(&p.boards[0]));
}

/// Byte 230 says that a text has a box. Altium wraps a text only in one, and only there shows special
/// strings that stand among other words or on several lines.
#[test]
fn a_text_keeps_its_box() {
    let boxed = |id, words: &str, justify| {
        let mut it = text(id, Layer::TopOverlay, words);
        let Kind::Text(t) = &mut it.kind else { unreachable!() };
        t.text_box = Some(TextBox { width: 12_700_000, height: 2_540_000, justify });
        it
    };
    let p = project(vec![], vec![boxed(1, ".project_title\r\n.revision1", 3), boxed(2, "Keep this side of the module clear", 5), text(3, Layer::TopOverlay, "Plain")]);
    let (doc, back) = there_and_back("boxes", &p);
    let boxes: Vec<_> = doc.texts().iter().map(|t| t.text_box()).collect();
    let (w, h) = (nm_to_units(12_700_000), nm_to_units(2_540_000));
    assert_eq!(boxes, [Some((w, h, 3)), Some((w, h, 5)), None]);
    let kept = |p: &Project| p.boards[0].items.iter().map(|i| if let Kind::Text(t) = &i.kind { (t.text.clone(), t.text_box) } else { unreachable!() }).collect::<Vec<_>>();
    assert_eq!(kept(&back), kept(&p));
    // Revision 12 did not read them, so only a board with one is to be imported again.
    assert!(board_read_otherwise(12, &p).is_some_and(|w| w.contains("boxes") && w.contains("import it again")));
    assert_eq!(board_read_otherwise(12, &project(vec![], vec![text(3, Layer::TopOverlay, "Plain")])), None);
}

/// Text in a box is warned about once for the board only when its justification or outline font
/// was not measured against Altium; measured ones draw as Altium does.
#[test]
fn text_that_wraps_in_altium_is_said() {
    let boxed = |id, layer, words: &str, share: f64, justify| {
        let mut it = text(id, layer, words);
        let Kind::Text(t) = &mut it.kind else { unreachable!() };
        t.font = coppercraft_model::pcb::TextFont::StrokeAltium;
        let width = coppercraft_model::stroke_font::width_spaced(words, t.height, true) as f64 * share;
        t.text_box = Some(TextBox { width: width as i64, height: 5_000_000, justify });
        it
    };
    let outline = |id, layer, words: &str, share: f64| {
        let mut it = boxed(id, layer, words, share, 3);
        let Kind::Text(t) = &mut it.kind else { unreachable!() };
        t.font = coppercraft_model::pcb::TextFont::TrueType { family: "Inter".into(), bold: false, italic: false };
        it
    };
    let said = |name: &str, items: Vec<Item>| {
        let (files, _) = render_new(&project(vec![], items)).unwrap();
        let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
        std::fs::write(dir.path().join("B.PcbDoc"), &files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
        std::fs::write(dir.path().join("P.PrjPcb"), "[Design]\r\nVersion=1.0\r\n\r\n[Document1]\r\nDocumentPath=B.PcbDoc\r\n\r\n[Parameter1]\r\nName=t\r\nValue=A long board name\r\n").unwrap();
        let warnings = import(&dir.path().join("P.PrjPcb")).unwrap().warnings;
        warnings.into_iter().filter(|w| w.contains(" in a box ")).collect::<Vec<_>>()
    };
    let top = Layer::TopOverlay;
    let fine = vec![boxed(1, top, "Fits its box", 1.2, 3), boxed(2, top, "Only just wider", 0.95, 3), boxed(3, top, "ONEWORD", 0.4, 3), text(4, top, "No box at all"), boxed(5, top, ".t", 20.0, 3)];
    assert_eq!(said("fine", fine), [""; 0]);
    let mut wrong = vec![boxed(1, Layer::Mechanical(1), "SHUTTER SYNC", 0.6, 1), outline(2, top, "Two\r\nlines", 2.0), boxed(3, top, ".t", 1.5, 1)];
    let w = said("wrong", wrong.clone());
    assert_eq!(w.len(), 1);
    assert!(w[0].starts_with("B.PcbDoc: 3 texts in a box have a justification or an outline font not measured against Altium") && w[0].contains("differ from Altium: \"A long board name\" on Top Silkscreen, \"Two lines\" on Top Silkscreen, \"SHUTTER SYNC\" on Mechanical 1. Check them"), "{}", w[0]);
    wrong.extend((4..9).map(|k| boxed(k, Layer::BottomOverlay, &format!("Again {}", k / 2), 0.5, 1)));
    let w = said("many", wrong);
    assert!(w[0].contains("8 texts") && w[0].contains("\"Again 2\" on Bottom Silkscreen (2 times)") && w[0].contains("on Top Silkscreen and 1 more. Check them before making Gerbers"), "{}", w[0]);
}

/// A box with an unmeasured justification says once what may differ from Altium.
#[test]
fn wrapped_text_says_what_may_differ_from_altium() {
    let mut it = text(1, Layer::TopOverlay, "Two\r\nlines");
    let Kind::Text(t) = &mut it.kind else { unreachable!() };
    t.font = coppercraft_model::pcb::TextFont::StrokeAltium;
    t.text_box = Some(TextBox { width: 20_000_000, height: 5_000_000, justify: 1 });
    let (files, _) = render_new(&project(vec![], vec![it])).unwrap();
    let dir = tempfile::Builder::new().prefix("wrapped-says").tempdir().unwrap();
    std::fs::write(dir.path().join("B.PcbDoc"), &files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    std::fs::write(dir.path().join("P.PrjPcb"), "[Design]\r\nVersion=1.0\r\n\r\n[Document1]\r\nDocumentPath=B.PcbDoc\r\n\r\n[Parameter1]\r\nName=t\r\nValue=A long board name\r\n").unwrap();
    let warnings = import(&dir.path().join("P.PrjPcb")).unwrap().warnings;
    let w: Vec<_> = warnings.into_iter().filter(|w| w.contains(" in a box ")).collect();
    assert_eq!(w.len(), 1);
    assert!(w[0].contains("1 text in a box has a justification or an outline font not measured against Altium") && w[0].contains("so the lines or where they sit may differ from Altium") && w[0].contains("\"Two lines\" on Top Silkscreen. Check it before making Gerbers"), "{}", w[0]);
}

/// On public boards boxed texts draw as their box wraps them, and come back with the same boxes.
#[test]
fn corpus_boxed_texts_wrap_and_keep_their_boxes() {
    let files = coppercraft_altium::corpus_files(&["PcbDoc"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_boxed_texts_wrap_and_keep_their_boxes", "COPPERCRAFT_CORPUS");
        return;
    }
    let boxes = |b: &Board| {
        let mut out: BTreeMap<_, usize> = BTreeMap::new();
        let parts = b.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| (c.designator.as_str(), i)));
        for (of, it) in parts.chain(b.items.iter().map(|i| ("", &**i))) {
            if let Kind::Text(t) = &it.kind && let Some(bx) = t.text_box {
                *out.entry((of.to_string(), format!("{:?}", t.layer), t.text.clone(), bx.width, bx.height, bx.justify)).or_default() += 1;
            }
        }
        out
    };
    let mut wrapped = 0;
    for (n, src) in files.into_iter().enumerate() {
        let p = import(&src).unwrap().project;
        let board = &p.boards[0];
        let parts = board.components.iter().flat_map(|c| c.footprint.items.iter());
        for it in parts.chain(board.items.iter().map(|i| &**i)) {
            let Kind::Text(t) = &it.kind else { continue };
            let Some(b) = t.text_box else { continue };
            let lines = coppercraft_shapes::font::text_lines(t);
            if lines.len() <= 1 {
                assert_eq!(lines[0].0, t.text, "board {n}: a one-line box changed its text");
                continue;
            }
            wrapped += 1;
            let measure = |s: &str| match &t.font {
                coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } => coppercraft_shapes::ttf::advance_sized(s, family, *bold, *italic, t.wide()),
                font => coppercraft_model::stroke_font::width_spaced(s, t.wide(), font.altium_spacing()),
            };
            for (line, _) in &lines {
                assert!(measure(line) <= b.width * 11 / 10 || !line.contains(' '), "board {n}: a line of {:?} is wider than its box", t.text);
            }
            let joined = lines.iter().map(|l| l.0.as_str()).collect::<Vec<_>>().join(" ");
            assert_eq!(joined, t.text.split_whitespace().collect::<Vec<_>>().join(" "), "board {n}: wrapping changed the words of {:?}", t.text);
        }
        let (_, back) = there_and_back(&format!("corpus-boxed{n}"), &p);
        assert!(boxes(board) == boxes(&back.boards[0]), "board {n}: texts or boxes changed after an export");
    }
    println!("  wrapped boxed texts on corpus boards: {wrapped}");
}

/// A TrueType text made here is written where Altium keeps it, and comes back on its baseline.
#[test]
fn a_true_type_text_made_here_comes_back_where_it_was() {
    let at = pt(1_000_000, 0);
    let font = TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false };
    let text = Text { layer: Layer::TopOverlay, at, text: "NOTE".into(), height: 1_500_000, width: None, stroke: 150_000, angle: 0.0, mirror: false, font, text_box: None, on_baseline: false };
    let p = project(vec![], vec![Item { id: Id(1), origin: None, net: None, kind: Kind::Text(text.clone()) }]);
    let (doc, back) = there_and_back("ttf-baseline", &p);
    let want = coppercraft_shapes::font::ink_baseline(&text);
    let rec = &doc.texts()[0];
    let got = pt(i64::from(rec.x()) * 254 / 100, i64::from(rec.y()) * 254 / 100);
    assert!((got.x - want.x).abs() <= 3 && (got.y - want.y).abs() <= 3, "written at {got:?}, not {want:?}");
    let came = back.boards[0].items.iter().find_map(|i| match &i.kind { Kind::Text(t) => Some(t.clone()), _ => None }).expect("the text came back");
    assert!(came.on_baseline, "{came:?}");
    let points = |t: &Text| -> Vec<Point> { coppercraft_shapes::font::board_outline(t).into_iter().flat_map(|p| p.outline).collect() };
    let (a, b) = (points(&text), points(&came));
    assert_eq!(a.len(), b.len());
    assert!(a.iter().zip(&b).all(|(p, q)| (p.x - q.x).abs() <= 3 && (p.y - q.y).abs() <= 3), "the outlines moved");
}

/// Boards from the corpus have the same texts in a new file.
#[test]
fn corpus_texts_come_back() {
    let files = coppercraft_altium::corpus_files(&["PcbDoc"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_texts_come_back", "COPPERCRAFT_CORPUS");
        return;
    }
    for (n, src) in files.into_iter().enumerate() {
        let p = import(&src).unwrap().project;
        let (_, back) = there_and_back(&format!("corpus{n}"), &p);
        let (was, now) = (texts(&p.boards[0]), texts(&back.boards[0]));
        println!("  board {n}: {} and {} texts", was.values().sum::<usize>(), now.values().sum::<usize>());
        assert!(was == now, "the texts of board {n} differ");
    }
}
