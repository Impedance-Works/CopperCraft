//! What an Altium board looks like when it is opened: its special strings and the layers its saved
//! view hides. Hand-made files only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{PcbDoc, Primitive, PropRecord, build};
use coppercraft_model::pcb::{Kind, Layer};

#[test]
fn special_strings_and_hidden_layers_come_in_and_go_back_unchanged() {
    let dir = std::env::temp_dir().join(format!("coppercraft-saved-view-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut doc = PcbDoc::from_compound(Compound::default());
    let view = "RENAMED=Altium Standard 2D`CFG2D.TOGGLELAYERS.SET=Signal.All~-1_Mechanical.All~-1_Mechanical.Exclude~ClassName=TLayerHash,16908301=1,16908303=1_Internal.All~-1_Standard.All~0_Standard.Include~ClassName=TLayerHash,16973830=1,16973837=1,16973839=1`CFG2D.OTHER=1";
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0"), ("2DCONFIGURATION", view), ("TOGGLELAYERS", "0000")]));
    doc.components_mut().push(PropRecord::from_pairs(&[("X", "1000mil"), ("Y", "1000mil"), ("ROTATION", "0"), ("LAYER", "TOP"), ("SOURCEDESIGNATOR", "R7"), ("NAMEON", "FALSE")]));
    doc.wide_strings_mut().push(build::wide_string(0, ".Designator"));
    let mut t = build::text(".Designator", 0, None);
    t.set_layer_id(69);
    t.set_x(10_000_000);
    t.set_y(10_000_000);
    t.set_height(600_000);
    t.set_component(Some(0));
    doc.texts_mut().push(t);
    let src = dir.join("Board.PcbDoc");
    doc.to_compound().write(&src).unwrap();

    let p = coppercraft_altium_import::import(&src).unwrap().project;
    let b = &p.boards[0];
    let hidden = &b.options.as_ref().expect("the saved view").hidden_layers;
    use Layer::*;
    assert_eq!(*hidden, [BottomOverlay, TopPaste, BottomPaste, TopSolder, BottomSolder, DrillGuide, Mechanical(13), Mechanical(15), DrillDrawing]);
    let c = &b.components[0];
    let text = c.footprint.items.iter().find_map(|i| if let Kind::Text(t) = &i.kind { Some(t) } else { None }).expect("the text");
    assert_eq!((text.text.as_str(), text.layer), (".Designator", Mechanical(13)), "the design keeps the string itself");
    assert_eq!(coppercraft_model::part_text::special(c, &text.text), "R7");

    let back = coppercraft_altium_import::writeback::export(&p, &src, &dir.join("out")).unwrap();
    assert!(back.changed.is_empty() && back.warnings.is_empty(), "{:?} {:?}", back.changed, back.warnings);
    let out = PcbDoc::read(&dir.join("out").join("Board.PcbDoc")).unwrap();
    let board = out.board().unwrap();
    assert_eq!(board.get("2DCONFIGURATION").as_deref(), Some(view));
    assert_eq!(board.get("TOGGLELAYERS").as_deref(), Some("0000"));
    let texts: Vec<_> = out.texts().iter().map(|t| out.text_string(t)).collect();
    assert!(texts.iter().any(|t| t.as_str() == ".Designator"), "{texts:?}");
    std::fs::remove_dir_all(&dir).ok();
}
