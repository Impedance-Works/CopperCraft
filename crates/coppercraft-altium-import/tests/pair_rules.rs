//! Design rules in a new Altium file: every kind with an Altium number is written, and widths per
//! layer stay with their layer. The boards are made up here.

use coppercraft_altium::ole::{Compound, Stream};
use coppercraft_altium::pcb::{PcbDoc, PropRecord, Record, RuleRecord};
use coppercraft_altium_import::writeback::{export, export_new};
use coppercraft_altium_import::{Imported, import};
use coppercraft_model::pcb::{DrcWaiver, StackKind};
use std::path::PathBuf;

const FILE: &str = "Board.PcbDoc";

#[allow(dead_code)]
struct Dir(PathBuf, tempfile::TempDir);

/// A board file with the copper layers `stack` (Altium id and name), `rules` and `waived` waivers.
fn board(test: &str, stack: &[(u8, &str)], rules: &[(u16, &[(&str, &str)])], waived: u32) -> (Dir, Imported) {
    let temp = tempfile::Builder::new().prefix(test).tempdir().unwrap();
    let d = Dir(temp.path().to_path_buf(), temp);
    std::fs::create_dir_all(d.0.join("in")).unwrap();
    let mut kv = vec![("RECORD".to_string(), "Board".to_string())];
    for (i, (id, name)) in stack.iter().enumerate() {
        let next = stack.get(i + 1).map_or(0, |n| n.0);
        kv.extend([("NAME", name.to_string()), ("NEXT", next.to_string()), ("COPTHICK", "1.4mil".into()), ("DIELTYPE", "1".into()), ("DIELHEIGHT", "8mil".into())].map(|(k, v)| (format!("LAYER{id}{k}"), v)));
    }
    let mut c = Compound::default();
    if waived > 0 {
        c.streams.push(Stream { path: "/WaivedViolations/Header".into(), data: waived.to_le_bytes().to_vec() });
        c.streams.push(Stream { path: "/WaivedViolations/Data".into(), data: b"kept".to_vec() });
    }
    let mut doc = PcbDoc::from_compound(c);
    doc.board_records_mut().push(PropRecord::from_pairs(&kv));
    for (code, pairs) in rules {
        let common = [("SCOPE1EXPRESSION", "All"), ("SCOPE2EXPRESSION", "All"), ("ENABLED", "TRUE"), ("PRIORITY", "1")];
        let mut raw = RuleRecord::from_pairs(&[pairs, &common[..]].concat()).raw().to_vec();
        raw[..2].copy_from_slice(&code.to_le_bytes());
        doc.rules_mut().push(RuleRecord::from_raw(raw));
    }
    let path = d.0.join("in").join(FILE);
    doc.to_compound().write(&path).unwrap();
    let imp = import(&path).unwrap();
    (d, imp)
}

/// The board of `imp` as a new Altium file, and what the export warned of.
fn fresh(d: &Dir, imp: &Imported) -> (PcbDoc, Vec<String>) {
    let to = d.0.join("new");
    std::fs::remove_dir_all(&to).ok();
    let r = export_new(&imp.project, &to).unwrap();
    let file = std::fs::read_dir(&to).unwrap().map(|e| e.unwrap().path()).find(|p| p.extension().is_some_and(|x| x == "PcbDoc")).unwrap();
    (PcbDoc::read(&file).unwrap(), r.warnings)
}

fn stack(doc: &PcbDoc) -> Vec<(u8, String)> {
    doc.copper_layers().into_iter().map(|l| (l.id, l.name)).collect()
}

fn text(s: &[(u8, &str)]) -> Vec<(u8, String)> {
    s.iter().map(|(i, n)| (*i, n.to_string())).collect()
}

const TWO: [(u8, &str); 2] = [(1, "Top"), (32, "Bottom")];

#[test]
fn length_acute_angle_and_vias_under_smd_rules_go_into_a_new_file() {
    let rules: [(u16, &[(&str, &str)]); 3] = [
        (3, &[("RULEKIND", "Length"), ("NAME", "Longest"), ("UNIQUEID", "AAAAAAAA"), ("MINLIMIT", "0mil"), ("MAXLIMIT", "1500mil")]),
        (21, &[("RULEKIND", "AcuteAngle"), ("NAME", "Corners"), ("UNIQUEID", "BBBBBBBB"), ("MINIMUM", "90.000")]),
        (17, &[("RULEKIND", "ViasUnderSMD"), ("NAME", "Under pads"), ("UNIQUEID", "CCCCCCCC"), ("ALLOWED", "FALSE")]),
    ];
    let (d, imp) = board("kinds", &TWO, &rules, 0);
    let (doc, warnings) = fresh(&d, &imp);
    for (code, pairs) in rules {
        let r = doc.rules().iter().find(|r| r.get("NAME").as_deref() == Some(pairs[1].1)).unwrap_or_else(|| panic!("{} is not written: {warnings:?}", pairs[1].1));
        assert_eq!(u16::from_le_bytes([r.raw()[0], r.raw()[1]]), code);
        for (k, v) in pairs {
            assert_eq!(r.get(k).as_deref(), Some(*v), "{k}");
        }
    }
}

#[test]
fn widths_per_layer_stay_with_their_layer() {
    // As in public boards: planes between the signal layers, and mid layers out of order.
    let was = [(1, "Top"), (39, "Ground"), (3, "Fast"), (2, "Slow"), (40, "Power"), (32, "Bottom")];
    let width: [(u16, &[(&str, &str)]); 1] = [(2, &[("RULEKIND", "Width"), ("NAME", "Pair"), ("UNIQUEID", "AAAAAAAA"), ("MIDLAYER1_MAXWIDTH", "6mil"), ("MIDLAYER2_MAXWIDTH", "10mil")])];
    let (d, mut imp) = board("widths", &was, &width, 0);
    let (doc, _) = fresh(&d, &imp);
    assert_eq!(stack(&doc), text(&was), "MidLayer 1 is Slow and MidLayer 2 is Fast, as they were");
    let r = doc.rules().iter().find(|r| r.get("NAME").as_deref() == Some("Pair")).unwrap();
    assert_eq!((r.get("MIDLAYER1_MAXWIDTH").as_deref(), r.get("MIDLAYER2_MAXWIDTH").as_deref()), (Some("6mil"), Some("10mil")));

    // A new name keeps the number, and a new layer takes a free one.
    let layers = &mut imp.project.boards[0].stack.layers;
    layers.iter_mut().find(|l| l.name == "Fast").unwrap().name = "Quick".into();
    assert_eq!(stack(&fresh(&d, &imp).0)[2], (3, "Quick".into()));
    let layers = &mut imp.project.boards[0].stack.layers;
    let at = layers.iter().position(|l| l.name == "Quick").unwrap();
    let mut more = layers[at].clone();
    (more.name, more.altium) = ("More".into(), None);
    layers.iter_mut().find(|l| l.name == "Quick").unwrap().name = "Fast".into();
    layers.insert(at, more);
    let ids = stack(&fresh(&d, &imp).0);
    assert_eq!((ids[2].clone(), ids[3].clone(), ids[4].clone()), ((4, "More".into()), (3, "Fast".into()), (2, "Slow".into())));
}

#[test]
fn a_board_drawn_here_numbers_its_mid_layers_in_order() {
    let (d, mut imp) = board("own", &[(1, "Top"), (39, "Ground"), (5, "A"), (2, "B"), (32, "Bottom")], &[], 0);
    let b = &mut imp.project.boards[0];
    b.stack.layers.iter_mut().for_each(|l| l.altium = None);
    assert_eq!(b.stack.layers.iter().filter(|l| l.kind == StackKind::Plane).count(), 1);
    assert_eq!(stack(&fresh(&d, &imp).0), text(&[(1, "Top"), (39, "Ground"), (2, "A"), (3, "B"), (32, "Bottom")]));
}

#[test]
fn waivers_that_are_not_carried_over_are_named() {
    let (d, mut imp) = board("waived", &TWO, &[], 3);
    let said = |w: &[String]| w.iter().filter(|w| w.contains("waived design rule violation")).cloned().collect::<Vec<_>>();
    assert!(said(&imp.warnings)[0].contains("3 waived"), "{:?}", imp.warnings);
    let source = d.0.join("in").join(FILE);
    let r = export(&imp.project, &source, &d.0.join("over")).unwrap();
    assert!(said(&r.warnings).is_empty(), "the original's own stay in the file");
    assert_eq!(PcbDoc::read(&d.0.join("over").join(FILE)).unwrap().compound.stream("/WaivedViolations/Data"), Some(&b"kept"[..]));

    let own = DrcWaiver { kind: "clearance".into(), items: vec![], message: "m".into(), reason: "r".into() };
    imp.project.boards[0].options.get_or_insert_with(Default::default).waivers.push(own);
    assert!(said(&fresh(&d, &imp).1)[0].contains("1 waived"));
    assert_eq!(said(&export(&imp.project, &source, &d.0.join("again")).unwrap().warnings).len(), 1);
}
