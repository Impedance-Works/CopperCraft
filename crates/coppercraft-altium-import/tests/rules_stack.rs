//! The layer stack, and it together with a design rule: import, edit, export over the original,
//! import again. The boards are made up here. (Rules alone: `rules_back.rs`.)

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{PcbDoc, PropRecord, Record, RuleRecord};
use coppercraft_altium_import::writeback::{Report, export};
use coppercraft_altium_import::{Imported, import};
use coppercraft_model::pcb::{Layer, Ply, StackKind, StackLayer};
use coppercraft_model::rules::{Rule, RuleKind};
use std::path::{Path, PathBuf};

const FILE: &str = "Board.PcbDoc";

#[allow(dead_code)]
struct Dir(PathBuf, tempfile::TempDir);

impl Dir {
    fn new(name: &str) -> Dir {
        let temp = tempfile::Builder::new().prefix(name).tempdir().unwrap();
        let d = temp.path().to_path_buf();
        std::fs::create_dir_all(d.join("in")).unwrap();
        Dir(d, temp)
    }
    fn source(&self) -> PathBuf {
        self.0.join("in").join(FILE)
    }
    fn out(&self, imp: &Imported, name: &str) -> (Report, Vec<u8>, PathBuf) {
        let to = self.0.join(name);
        let r = export(&imp.project, &self.source(), &to).unwrap();
        (r, std::fs::read(to.join(FILE)).unwrap(), to.join(FILE))
    }
}

type Kv = Vec<(String, String)>;

const TOP: u32 = 0x0100_0001;
const MID: u32 = 0x0100_0002;
const BOTTOM: u32 = 0x0100_FFFF;

/// The current keys of a three layer board, with two plies in its second gap, as Altium writes
/// them: a stack row, its cache copy and the V8 copy.
fn current() -> Kv {
    type Row = (u32, &'static str, &'static [(&'static str, &'static str)]);
    let rows: [Row; 8] = [
        (0x0103_000A, "Top Solder", &[("DIELTYPE", "3"), ("DIELCONST", "3.500"), ("DIELHEIGHT", "0.5mil"), ("DIELMATERIAL", "Resist")]),
        (TOP, "Top", &[("COPTHICK", "1.4mil")]),
        (0x0104_0001, "PP 1", &[("DIELTYPE", "2"), ("DIELCONST", "4.100"), ("DIELHEIGHT", "4mil"), ("DIELMATERIAL", "PP-006\r")]),
        (MID, "Inner", &[("COPTHICK", "0.7mil")]),
        (0x0104_0002, "Core A", &[("DIELTYPE", "1"), ("DIELCONST", "4.500"), ("DIELHEIGHT", "20mil"), ("DIELMATERIAL", "Core-039")]),
        (0x0104_0003, "Core B", &[("DIELTYPE", "1"), ("DIELCONST", "4.500"), ("DIELHEIGHT", "20mil"), ("DIELMATERIAL", "Core-039")]),
        (BOTTOM, "Bottom", &[("COPTHICK", "1.4mil")]),
        (0x0103_000B, "Bottom Solder", &[("DIELTYPE", "3"), ("DIELCONST", "3.500"), ("DIELHEIGHT", "0.5mil"), ("DIELMATERIAL", "Resist")]),
    ];
    let mut kv = vec![];
    for (i, (id, name, more)) in rows.iter().enumerate() {
        for (p, guid) in [(format!("V9_STACK_LAYER{i}_"), true), (format!("V9_CACHE_LAYER{i}_"), true), (format!("LAYER_V8_{i}"), false)] {
            if guid {
                kv.push((format!("{p}ID"), format!("{{ROW{i}}}")));
            }
            kv.push((format!("{p}NAME"), (*name).into()));
            kv.push((format!("{p}LAYERID"), id.to_string()));
            kv.extend(more.iter().map(|(k, v)| (format!("{p}{k}"), (*v).to_string())));
        }
    }
    kv
}

/// The older keys of the same board.
fn older() -> Kv {
    [
        ("TOPTYPE", "3"), ("TOPCONST", "3.500"), ("TOPHEIGHT", "0.5mil"), ("TOPMATERIAL", "Resist"),
        ("BOTTOMTYPE", "3"), ("BOTTOMCONST", "3.500"), ("BOTTOMHEIGHT", "0.5mil"), ("BOTTOMMATERIAL", "Resist"),
        ("LAYER1NAME", "Top"), ("LAYER1NEXT", "2"), ("LAYER1COPTHICK", "1.4mil"),
        ("LAYER1DIELTYPE", "2"), ("LAYER1DIELCONST", "4.100"), ("LAYER1DIELHEIGHT", "4mil"), ("LAYER1DIELMATERIAL", "PP-006"),
        ("LAYER2NAME", "Inner"), ("LAYER2NEXT", "32"), ("LAYER2COPTHICK", "0.7mil"),
        ("LAYER2DIELTYPE", "1"), ("LAYER2DIELCONST", "4.500"), ("LAYER2DIELHEIGHT", "40mil"), ("LAYER2DIELMATERIAL", "Core-039"),
        ("LAYER32NAME", "Bottom"), ("LAYER32NEXT", "0"), ("LAYER32COPTHICK", "1.4mil"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .to_vec()
}

fn rule(code: u16, pairs: &[(&str, &str)]) -> RuleRecord {
    let mut raw = RuleRecord::from_pairs(pairs).raw().to_vec();
    raw[..2].copy_from_slice(&code.to_le_bytes());
    RuleRecord::from_raw(raw)
}

fn write(path: &Path, board: &Kv) {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(board));
    let common = [("SCOPE1EXPRESSION", "All"), ("SCOPE2EXPRESSION", "All"), ("ENABLED", "TRUE"), ("PRIORITY", "1")];
    let with = |kv: &[(&'static str, &'static str)]| [kv, &common].concat();
    // A key we have no meaning for stays as it is.
    doc.rules_mut().push(rule(0, &with(&[("RULEKIND", "Clearance"), ("NAME", "Clearance"), ("UNIQUEID", "AAAAAAAA"), ("GAP", "6mil"), ("SOMETHINGNEW", "7")])));
    doc.rules_mut().push(rule(2, &with(&[("RULEKIND", "Width"), ("NAME", "Width"), ("UNIQUEID", "BBBBBBBB"), ("MINLIMIT", "5mil"), ("MAXLIMIT", "50mil"), ("PREFEREDWIDTH", "8mil")])));
    doc.to_compound().write(path).unwrap();
}

fn both() -> Kv {
    [vec![("RECORD".to_string(), "Board".to_string())], current(), older()].concat()
}

fn stack(imp: &mut Imported) -> &mut Vec<StackLayer> {
    &mut imp.project.boards[0].stack.layers
}

fn layer<'a>(imp: &'a mut Imported, name: &str) -> &'a mut StackLayer {
    stack(imp).iter_mut().find(|l| l.name == name).unwrap_or_else(|| panic!("no layer {name}"))
}

fn named(imp: &mut Imported, name: &str) -> usize {
    imp.project.boards[0].rules.iter().position(|r| r.name() == name).unwrap_or_else(|| panic!("no rule {name}"))
}

/// The stack as (name, kind, thickness, material, Dk, ply).
type Seen = Vec<(String, StackKind, i64, String, Option<f64>, Option<Ply>)>;
fn seen(imp: &Imported) -> Seen {
    imp.project.boards[0].stack.layers.iter().map(|l| (l.name.clone(), l.kind, l.thickness, l.material.clone(), l.dielectric_constant, l.ply)).collect()
}

#[test]
fn copper_layers_keep_altiums_numbers_and_an_import_without_them_still_exports_unchanged() {
    let d = Dir::new("numbers");
    for keys in [both(), current(), older()] {
        write(&d.source(), &keys);
        let mut imp = import(&d.source()).unwrap();
        let ids: Vec<u8> = stack(&mut imp).iter().filter_map(|l| l.altium).collect();
        assert_eq!(ids, [1, 2, 32]);
        // A project imported before the numbers were kept: that they are missing is no edit.
        let (_, now, _) = d.out(&imp, "now");
        stack(&mut imp).iter_mut().for_each(|l| l.altium = None);
        let (r, before, _) = d.out(&imp, "before");
        assert!(r.warnings.is_empty() && r.changed.is_empty(), "{r:?}");
        assert_eq!(before, now);
    }
}

#[test]
fn the_stack_comes_from_the_current_keys() {
    let d = Dir::new("read");
    // Without the older keys too: some files have only these.
    for (keys, thick) in [(both(), "both"), (current(), "current only")] {
        write(&d.source(), &keys);
        let mut imp = import(&d.source()).unwrap();
        assert!(imp.warnings.iter().all(|w| !w.contains("stack")), "{thick}: {:?}", imp.warnings);
        assert_eq!(imp.project.boards[0].stack.copper_count(), 3, "{thick}");
        let l = layer(&mut imp, "Top Solder").clone();
        assert_eq!((l.thickness, l.material.as_str(), l.dielectric_constant), (12_700, "Resist", Some(3.5)));
        let l = layer(&mut imp, "PP 1").clone();
        assert_eq!((l.thickness, l.material.as_str(), l.dielectric_constant, l.ply), (101_600, "PP-006", Some(4.1), Some(Ply::Prepreg)));
        assert_eq!((layer(&mut imp, "Core A").ply, layer(&mut imp, "Core B").thickness), (Some(Ply::Core), 508_000));
        assert_eq!(layer(&mut imp, "Bottom").layer, Some(Layer::Copper(2)));
    }
}

#[test]
fn an_assumed_stack_value_is_a_warning() {
    let d = Dir::new("assumed");
    let mut keys = older();
    keys.retain(|(k, _)| k != "LAYER1DIELHEIGHT" && k != "LAYER1DIELCONST");
    write(&d.source(), &keys);
    let mut imp = import(&d.source()).unwrap();
    let w: Vec<_> = imp.warnings.iter().filter(|w| w.contains("assumed")).collect();
    assert!(w.len() == 1 && w[0].contains("Dielectric 1"), "{:?}", imp.warnings);
    assert_eq!(layer(&mut imp, "Dielectric 1").dielectric_constant, None, "a Dk is not made up");

    write(&d.source(), &vec![("RECORD".into(), "Board".into())]);
    let imp = import(&d.source()).unwrap();
    assert!(imp.warnings.iter().any(|w| w.contains("gives no layer stack")), "{:?}", imp.warnings);
}

#[test]
fn an_untouched_board_is_written_byte_for_byte() {
    let d = Dir::new("same");
    for keys in [both(), current(), older(), vec![("LAYER1NAME".into(), "Top".into())]] {
        write(&d.source(), &keys);
        let mut imp = import(&d.source()).unwrap();
        let original = std::fs::read(d.source()).unwrap();
        let (r, bytes, _) = d.out(&imp, "out");
        assert!(r.changed.is_empty() && r.added.is_empty() && r.deleted.is_empty() && r.warnings.is_empty(), "{r:?}");
        assert!(bytes == original);

        // A project from before the mask, plies and types were read lacks them, which is no edit.
        let b = &mut imp.project.boards[0];
        b.imported = 1;
        b.rules.iter_mut().for_each(|r| r.remove("DRCCHECK"));
        let (r, bytes, _) = d.out(&imp, "rules");
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert!(bytes == original);
    }
}

#[test]
fn rule_and_stack_edits_reach_every_copy_and_come_back() {
    let d = Dir::new("edit");
    write(&d.source(), &both());
    let mut imp = import(&d.source()).unwrap();
    let k = named(&mut imp, "Clearance");
    imp.project.boards[0].rules[k].set("GAP", "9mil");
    let k = named(&mut imp, "Width");
    imp.project.boards[0].rules[k].set_name("Breite \u{3a9}");
    let l = layer(&mut imp, "PP 1");
    (l.thickness, l.dielectric_constant, l.ply) = (127_000, Some(3.9), Some(Ply::Core));
    l.material = "PP-007".into();
    layer(&mut imp, "Inner").thickness = 35_560;
    layer(&mut imp, "Core B").thickness = 254_000;
    layer(&mut imp, "Top Solder").thickness = 25_400;

    let (r, _, file) = d.out(&imp, "out");
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!((r.changed.get("Rules6"), r.changed.get("Board6")), (Some(&2), Some(&1)));
    let doc = PcbDoc::read(&file).unwrap();
    let b = doc.board().unwrap();
    let is = |keys: &[&str], v: &str| keys.iter().for_each(|k| assert_eq!(b.get(k).as_deref(), Some(v), "{k}"));
    is(&["V9_STACK_LAYER2_DIELHEIGHT", "V9_CACHE_LAYER2_DIELHEIGHT", "LAYER_V8_2DIELHEIGHT", "LAYER1DIELHEIGHT"], "5mil");
    is(&["V9_STACK_LAYER2_DIELCONST", "V9_CACHE_LAYER2_DIELCONST", "LAYER_V8_2DIELCONST", "LAYER1DIELCONST"], "3.900");
    is(&["V9_STACK_LAYER2_DIELTYPE", "V9_CACHE_LAYER2_DIELTYPE", "LAYER_V8_2DIELTYPE", "LAYER1DIELTYPE"], "1");
    is(&["LAYER1DIELMATERIAL"], "PP-007");
    is(&["V9_STACK_LAYER2_DIELMATERIAL"], "PP-007\r");
    is(&["V9_STACK_LAYER3_COPTHICK", "V9_CACHE_LAYER3_COPTHICK", "LAYER_V8_3COPTHICK", "LAYER2COPTHICK"], "1.4mil");
    is(&["V9_STACK_LAYER0_DIELHEIGHT", "TOPHEIGHT"], "1mil");
    // The older key holds both plies' height.
    is(&["V9_STACK_LAYER5_DIELHEIGHT"], "10mil");
    is(&["V9_STACK_LAYER4_DIELHEIGHT"], "20mil");
    is(&["LAYER2DIELHEIGHT"], "30mil");
    is(&["BOTTOMHEIGHT"], "0.5mil");
    // Nothing else in the record moved, nor any other stream.
    let old = PcbDoc::read(&d.source()).unwrap();
    assert_eq!(old.compound.streams.len(), doc.compound.streams.len());
    for (a, b) in old.compound.streams.iter().zip(&doc.compound.streams) {
        assert!(a.path == b.path && (a.data == b.data || ["/Board6/Data", "/Rules6/Data"].contains(&a.path.as_str())), "{}", a.path);
    }
    let (was, now) = (old.board().unwrap().pairs(), b.pairs());
    assert_eq!(was.len(), now.len());
    assert_eq!(was.iter().zip(&now).filter(|(a, b)| a != b).count(), 4 * 4 + 4 + 4 + 3 + 1);

    let r = &doc.rules()[0];
    assert_eq!((r.get("GAP").as_deref(), r.get("SOMETHINGNEW").as_deref()), (Some("9mil"), Some("7")));
    assert_eq!(&r.raw()[..2], &[0, 0]);
    assert_eq!(&doc.rules()[1].raw()[..2], &[2, 0]);

    let mut back = import(&file).unwrap();
    assert_eq!(seen(&back), seen(&imp));
    let k = named(&mut back, "Breite \u{3a9}");
    assert_eq!(back.project.boards[0].rules[k].unique_id(), "BBBBBBBB");
    assert_eq!(back.project.boards[0].rules.len(), imp.project.boards[0].rules.len());
}

#[test]
fn a_project_from_an_older_import_writes_only_its_edits() {
    let d = Dir::new("older");
    write(&d.source(), &both());
    let mut imp = import(&d.source()).unwrap();
    // The stack as it was read then: no mask values or types, one dielectric a gap.
    imp.project.boards[0].imported = 1;
    let ls = stack(&mut imp);
    ls.retain(|l| l.name != "Core B");
    for l in ls.iter_mut() {
        l.ply = None;
        match l.name.as_str() {
            "Top Solder" | "Bottom Solder" => (l.thickness, l.material, l.dielectric_constant) = (10_000, String::new(), None),
            "PP 1" => l.name = "Dielectric 1".into(),
            "Core A" => (l.name, l.thickness) = ("Dielectric 2".into(), 1_016_000),
            _ => {}
        }
    }
    let original = std::fs::read(d.source()).unwrap();
    let (r, bytes, _) = d.out(&imp, "same");
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(bytes == original);

    layer(&mut imp, "Dielectric 1").thickness = 127_000;
    let (r, _, file) = d.out(&imp, "out");
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let (was, now) = (PcbDoc::read(&d.source()).unwrap().board().unwrap().pairs(), PcbDoc::read(&file).unwrap().board().unwrap().pairs());
    assert_eq!(was.iter().zip(&now).filter(|(a, b)| a != b).count(), 4, "the height and its three copies");
}

#[test]
fn stack_edits_the_file_has_no_place_for_are_named() {
    let d = Dir::new("named");
    write(&d.source(), &both());
    let mut imp = import(&d.source()).unwrap();
    let original = std::fs::read(d.source()).unwrap();
    layer(&mut imp, "Inner").kind = StackKind::Plane;
    stack(&mut imp).retain(|l| l.name != "Core B");
    let (r, bytes, _) = d.out(&imp, "out");
    assert!(r.warnings.len() == 1 && r.warnings[0].contains("Layer Stack Manager"), "{:?}", r.warnings);
    let named: Vec<_> = r.unwritten.iter().map(|u| (u.object.as_str(), u.what.as_str())).collect();
    assert_eq!(named, [("Inner", "1 dielectrics below it, where the file has 2"), ("Inner", "kind (signal or plane)")]);
    assert!(bytes == original);
}

#[test]
fn a_changed_clearance_leaves_no_old_value_in_its_rule() {
    let d = Dir::new("generic");
    write(&d.source(), &both());
    let mut doc = PcbDoc::read(&d.source()).unwrap();
    let rec = &mut doc.rules_mut()[0];
    let gap = rec.get("GAP").unwrap();
    rec.set("GENERICCLEARANCE", &gap);
    doc.write(&d.source()).unwrap();
    let mut imp = import(&d.source()).unwrap();
    let k = named(&mut imp, "Clearance");
    let rules = &mut imp.project.boards[0].rules;
    // A project edited before rules.set kept the two in step, and a new rule with `GAP` only.
    rules[k].set("GAP", "9mil");
    let mut new = Rule::new(RuleKind::Clearance, "New", 1);
    new.set("GAP", "0.2mm");
    rules.push(new);
    let (r, _, file) = d.out(&imp, "out");
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let doc = PcbDoc::read(&file).unwrap();
    for name in ["Clearance", "New"] {
        let r = doc.rules().iter().find(|r| r.get("NAME").as_deref() == Some(name)).unwrap();
        assert!(r.get("GAP").is_some() && r.get("GAP") == r.get("GENERICCLEARANCE"), "{name}: {:?} {:?}", r.get("GAP"), r.get("GENERICCLEARANCE"));
    }
}

/// Altium has a key for the gaps by object type in every Clearance rule, empty when there are none.
#[test]
fn a_new_clearance_empties_the_table_by_object_type_in_its_place() {
    let d = Dir::new("table");
    write(&d.source(), &both());
    let mut doc = PcbDoc::read(&d.source()).unwrap();
    for (key, v) in [("GENERICCLEARANCE", "6mil"), ("OBJECTCLEARANCES", "ClearanceObj_Via-ClearanceObj_Via:72835"), ("LASTKEY", "1")] {
        doc.rules_mut()[0].set(key, v);
    }
    doc.write(&d.source()).unwrap();
    let was = PcbDoc::read(&d.source()).unwrap().rules()[0].pairs();
    // As `set_gap` leaves it, and as it did before: without the key.
    for (dir, old) in [("now", false), ("before", true)] {
        let mut imp = import(&d.source()).unwrap();
        let k = named(&mut imp, "Clearance");
        let rules = &mut imp.project.boards[0].rules;
        rules[k].set_gap("9mil");
        if old {
            rules[k].remove("OBJECTCLEARANCES");
        }
        let mut new = Rule::new(RuleKind::Clearance, "New", 1);
        new.set_gap("0.2mm");
        rules.push(new);
        let (_, _, file) = d.out(&imp, dir);
        let doc = PcbDoc::read(&file).unwrap();
        let of = |name: &str| doc.rules().iter().find(|r| r.get("NAME").as_deref() == Some(name)).unwrap();
        let want: Vec<_> = was.iter().map(|(k, v)| (k.clone(), match k.as_str() { "GAP" | "GENERICCLEARANCE" => "9mil".into(), "OBJECTCLEARANCES" => String::new(), _ => v.clone() })).collect();
        assert_eq!(of("Clearance").pairs(), want, "{dir}");
        assert_eq!(of("New").get("OBJECTCLEARANCES").as_deref(), Some(""), "{dir}");
    }
}

/// A mechanical layer's name is read from the current stack keys, not a stale copy.
#[test]
fn a_mechanical_layer_name_is_read_from_the_current_stack_keys() {
    let d = Dir::new("mech-name");
    let mut keys = both();
    keys.extend([
        ("V9_STACK_LAYER8_NAME", "Assembly"),
        ("V9_STACK_LAYER8_LAYERID", "16908289"),
        ("LAYER_V8_8NAME", "Stale"),
        ("LAYER_V8_8LAYERID", "16908289"),
    ].map(|(k, v)| (k.to_string(), v.to_string())));
    write(&d.source(), &keys);
    let imp = import(&d.source()).unwrap();
    assert_eq!(imp.project.boards[0].mechanical_names.get(&1).map(String::as_str), Some("Assembly"));
}
