//! Pads and vias written without an Altium original keep the values Altium stores in them from
//! the board's rules (#942). Hand-made boards only.

use coppercraft_altium::pcb::{PcbDoc, Primitive};
use coppercraft_altium_import::writeback::render_new;
use coppercraft_model::geom::pt;
use coppercraft_model::pcb::{Board, Expansion, Hole, Item, Kind, Layer, Net, NetId, Pad, PadShape, Sides, Via, ViaMask};
use coppercraft_model::rules::{Rule, RuleKind};
use coppercraft_model::{Id, Project};

const MIL: i32 = 10_000;

fn pad(id: u64, hole: Option<bool>, net: Option<NetId>, expansion: Expansion) -> Item {
    let hole = hole.map(|plated| Hole { diameter: 500_000, slot: None, plated });
    let layer = if hole.is_some() { Layer::MultiLayer } else { Layer::Copper(0) };
    let p = Pad { name: id.to_string(), at: pt(0, 0), angle: 0.0, layer, shape: PadShape::Rect, size: pt(1_000_000, 1_000_000), bottom: None, mid: None, mid_layers: None, expansion, hole, net };
    Item { id: Id(id), origin: None, net, kind: Kind::Pad(p) }
}

fn via(id: u64, net: Option<NetId>, mask: ViaMask) -> Item {
    Item { id: Id(id), origin: None, net, kind: Kind::Via(Via { at: pt(0, 0), diameter: 406_400, hole: 203_200, from: Layer::Copper(0), to: Layer::Copper(1), mask }) }
}

fn rule(kind: RuleKind, name: &str, priority: i64, scope: &str, values: &[(&str, &str)]) -> Rule {
    let mut r = Rule::new(kind, name, priority);
    r.set_scope1(scope);
    values.iter().for_each(|(k, v)| r.set(k, *v));
    r
}

fn written(items: Vec<Item>, rules: Vec<Rule>) -> PcbDoc {
    let nets = ["GND", "HV"].map(|n| Net { name: n.into() }).to_vec();
    let b = Board { name: "B".into(), file: "B.PcbDoc".into(), nets, rules, items: items.into_iter().map(Into::into).collect(), ..Default::default() };
    let mut p = Project::new("P");
    p.boards.push(b.into());
    let (files, _) = render_new(&p).unwrap();
    PcbDoc::from_bytes(&files.iter().find(|f| f.0 == "B.PcbDoc").unwrap().1).unwrap()
}

fn int(m: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(m[at..at + 4].try_into().unwrap())
}

/// Width, spokes, gap, expansion, clearance, paste and mask, in mil.
fn pad_values(m: &[u8]) -> [i32; 7] {
    [int(m, 68) / MIL, i32::from(m[72]), int(m, 74) / MIL, int(m, 78) / MIL, int(m, 82) / MIL, int(m, 86) / MIL, int(m, 90) / MIL]
}

fn via_values(m: &[u8]) -> [i32; 6] {
    [int(m, 32) / MIL, i32::from(m[36]), int(m, 38) / MIL, int(m, 42) / MIL, int(m, 46) / MIL, int(m, 54) / MIL]
}

#[test]
fn a_pad_without_a_hole_is_plated_and_one_with_a_hole_says_what_it_is() {
    let doc = written([None, Some(true), Some(false)].into_iter().zip(1..).map(|(h, i)| pad(i, h, None, Expansion::default())).collect(), vec![]);
    assert_eq!(doc.pads().iter().map(|p| p.plated()).collect::<Vec<_>>(), [true, true, false]);
}

#[test]
fn pads_and_vias_have_the_values_of_the_rules_that_apply_to_them() {
    let rules = vec![
        rule(RuleKind::PlaneConnect, "Connect", 1, "All", &[("PAD.PLANECONNECTSTYLE", "Relief"), ("PAD.RELIEFCONDUCTORWIDTH", "15mil"), ("PAD.RELIEFENTRIES", "2"), ("PAD.RELIEFAIRGAP", "11mil"), ("PAD.RELIEFEXPANSION", "12mil"), ("VIA.PLANECONNECTSTYLE", "Direct"), ("VIA.RELIEFCONDUCTORWIDTH", "9mil"), ("VIA.RELIEFENTRIES", "4"), ("VIA.RELIEFAIRGAP", "8mil"), ("VIA.RELIEFEXPANSION", "7mil")]),
        rule(RuleKind::PlaneClearance, "High voltage", 1, "InNet('HV')", &[("CLEARANCE", "30mil")]),
        rule(RuleKind::PlaneClearance, "Clearance", 2, "All", &[("CLEARANCE", "13mil")]),
        rule(RuleKind::SolderMaskExpansion, "Closed vias", 1, "IsVia", &[("EXPANSION", "-400mil")]),
        rule(RuleKind::SolderMaskExpansion, "Mask", 2, "All", &[("EXPANSION", "3mil")]),
        rule(RuleKind::PasteMaskExpansion, "Paste", 1, "All", &[("EXPANSION", "-1mil")]),
    ];
    let own = Expansion { mask: Some(127_000), paste: Some(-50_800), ..Default::default() };
    let open = ViaMask { open: Sides { top: true, bottom: true }, expansion: Some(50_800), protection: None };
    let doc = written(vec![pad(1, Some(true), Some(NetId(0)), Expansion::default()), pad(2, None, Some(NetId(1)), own), via(3, Some(NetId(0)), ViaMask::default()), via(4, Some(NetId(1)), ViaMask::default()), via(5, Some(NetId(0)), open)], rules);
    let pads: Vec<&[u8]> = doc.pads().iter().map(|p| p.prim().sub(4)).collect();
    assert_eq!(pad_values(pads[0]), [15, 2, 11, 12, 13, -1, 3]);
    assert_eq!(pad_values(pads[1]), [15, 2, 11, 12, 30, -2, 5]);
    // The style, and where each value is from: 0 not set, 1 a rule, 2 by hand.
    assert_eq!((pads[0][67], &pads[0][95..103]), (1, &[0, 1, 1, 1, 1, 1, 1, 1][..]));
    assert_eq!((pads[1][67], &pads[1][95..103]), (0, &[0, 0, 1, 1, 1, 1, 2, 2][..]));
    let vias: Vec<&[u8]> = doc.vias().iter().map(|v| v.prim().sub(0)).collect();
    // The mask rule takes no more than the via's 16 mil off it.
    assert_eq!(via_values(vias[0]), [9, 4, 8, 7, 13, -16]);
    assert_eq!(via_values(vias[1]), [9, 4, 8, 7, 30, -16]);
    assert_eq!((vias[0][31], &vias[0][59..67]), (2, &[0, 1, 1, 1, 1, 1, 0, 2][..]), "a covered via takes the rule's mask as its own");
    // A mask of the via's own stays.
    assert_eq!((via_values(vias[2]), vias[2][66]), ([9, 4, 8, 7, 13, 2], 2));
}

/// Altium's defaults where the board has no such rule.
#[test]
fn a_board_without_rules_has_altiums_default_values() {
    let doc = written(vec![pad(1, Some(true), None, Expansion::default()), pad(3, Some(false), None, Expansion::default()), pad(4, Some(false), Some(NetId(0)), Expansion::default()), via(2, None, ViaMask::default())], vec![]);
    assert!(doc.pads().iter().all(|p| pad_values(p.prim().sub(4)) == [10, 4, 10, 20, 20, 0, 4]));
    // Only a hole with neither plating nor a net has no way to join a plane.
    assert_eq!(doc.pads().iter().map(|p| (p.prim().sub(4)[67], p.prim().sub(4)[96])).collect::<Vec<_>>(), [(1, 1), (0, 0), (1, 1)]);
    assert_eq!(via_values(doc.vias()[0].prim().sub(0)), [10, 4, 10, 20, 20, 4]);
}

/// `file` in the project's folder or one below it.
fn original(dir: &std::path::Path, file: &str) -> std::path::PathBuf {
    let below = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir());
    let found = std::iter::once(dir.to_path_buf()).chain(below).map(|d| d.join(file)).find(|p| p.is_file());
    found.expect("the board file is not in the project's folder")
}

/// The fields this file is about: name, offset, bytes, and the byte that says where it is from.
const PAD: [(&str, usize, usize, usize); 9] = [("plated", 60, 1, 0), ("style", 67, 1, 95), ("width", 68, 4, 96), ("spokes", 72, 2, 97), ("gap", 74, 4, 98), ("expansion", 78, 4, 99), ("clearance", 82, 4, 100), ("paste", 86, 4, 101), ("mask", 90, 4, 102)];
const VIA: [(&str, usize, usize, usize); 7] = [("style", 31, 1, 59), ("width", 32, 4, 60), ("spokes", 36, 2, 61), ("gap", 38, 4, 62), ("expansion", 42, 4, 63), ("clearance", 46, 4, 64), ("mask", 54, 4, 66)];

/// On real boards: how many of the values are the ones Altium had.
#[test]
fn corpus_pads_and_vias_keep_altiums_values() {
    use std::collections::BTreeMap;
    let files = coppercraft_altium::corpus_files(&["PrjPcb"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_pads_and_vias_keep_altiums_values", "COPPERCRAFT_CORPUS");
        return;
    }
    for prj in files {
        let p = coppercraft_altium_import::import(&prj).unwrap().project;
        let (files, _) = render_new(&p).unwrap();
        for b in &p.boards {
            let was = PcbDoc::read(&original(prj.parent().unwrap(), &b.file)).unwrap();
            let now = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(&b.file)).unwrap().1).unwrap();
            // Layer, place and name find a pad again; place and layers a via.
            let pads = |d: &PcbDoc| d.pads().iter().map(|p| ((p.layer_id(), p.x(), p.y(), p.name()), p.prim().sub(4).to_vec())).collect::<BTreeMap<_, _>>();
            let vias = |d: &PcbDoc| d.vias().iter().map(|v| ((0, v.x(), v.y(), String::new()), v.prim().sub(0).to_vec())).collect::<BTreeMap<_, _>>();
            for (kind, fields, was, now) in [("pad", &PAD[..], pads(&was), pads(&now)), ("via", &VIA[..], vias(&was), vias(&now))] {
                let both: Vec<_> = was.iter().filter_map(|(k, m)| Some((m, now.get(k)?))).collect();
                println!("{} of {} {kind}s found again", both.len(), was.len());
                for &(name, at, len, from) in fields {
                    let same = both.iter().filter(|(a, b)| a[at..at + len] == b[at..at + len]).count();
                    let state = both.iter().filter(|(a, b)| a[from] == b[from]).count();
                    println!("  {kind} {name}: {same} of {} the same, {state} from the same place", both.len());
                }
            }
        }
    }
}
