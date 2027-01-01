//! A change planted in any kind of object of a KiCad project is found, and equal projects give nothing.

mod common;

use common::temp_dir;
use coppercraft_kicad::compare::{Change, What, compare, compare_texts};
use std::path::{Path, PathBuf};

const PRO: &str = r#"{"board":{"design_settings":{"rules":{"min_clearance":0.15}}},
  "net_settings":{"classes":[{"name":"Default","clearance":0.2},{"name":"Power","clearance":0.3,"track_width":0.5}]}}"#;

const SCH: &str = r#"(kicad_sch (version 20260306) (uuid "root")
  (lib_symbols (symbol "demo:R" (property "Reference" "R") (symbol "R_0_1" (rectangle (start -1 -2) (end 1 2)))))
  (wire (pts (xy 10 10) (xy 20 10)) (uuid "w1"))
  (label "VIN" (at 10 10 0) (uuid "l1"))
  (text "note" (at 30 30 0) (uuid "t1"))
  (symbol (lib_id "demo:R") (at 40 40 0) (uuid "s1") (property "Reference" "R1" (at 41 39 0)) (property "Value" "1k" (at 41 41 0)) (pin "1" (uuid "p1"))))"#;

const PCB: &str = r#"(kicad_pcb (version 20260206)
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
  (footprint "demo:R_0805" (layer "F.Cu") (uuid "f1") (at 50 50) (property "Reference" "R1" (at 0 -1) (uuid "f1r"))
    (pad "1" smd rect (at -1 0) (size 1 1.2) (layers "F.Cu") (net "VIN") (uuid "f1p1"))
    (pad "2" smd rect (at 1 0) (size 1 1.2) (layers "F.Cu") (net "GND") (uuid "f1p2")))
  (segment (start 49 50) (end 40 50) (width 0.25) (layer "F.Cu") (net "VIN") (uuid "k1"))
  (via (at 40 50) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net "VIN") (uuid "v1"))
  (zone (net "GND") (layer "B.Cu") (uuid "z1") (connect_pads (clearance 0.3)) (polygon (pts (xy 0 0) (xy 100 0) (xy 100 100))))
  (gr_text "REV A" (at 5 5) (layer "F.SilkS") (uuid "g1") (effects (font (size 1 1) (thickness 0.15)))))"#;

const RULES: &str = "(version 1)\n# ours\n(rule \"hv\" (constraint clearance (min 2mm)) (condition \"A.NetClass == 'HV'\"))\n";

fn project(tag: &str, stem: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = temp_dir(tag);
    for (ext, text) in files {
        std::fs::write(dir.join(format!("{stem}.{ext}")), text).unwrap();
    }
    dir
}

const FILES: [(&str, &str); 4] = [("kicad_pro", PRO), ("kicad_sch", SCH), ("kicad_pcb", PCB), ("kicad_dru", RULES)];

/// The differences from the plain project to the one with `from` replaced by `to` in one file.
fn planted(ext: &str, from: &str, to: &str) -> Vec<Change> {
    let was = project("was", "demo", &FILES);
    let changed: Vec<(&str, String)> = FILES.iter().map(|(e, t)| (*e, if *e == ext { assert!(t.contains(from), "{from}"); t.replacen(from, to, 1) } else { t.to_string() })).collect();
    let now = project("now", "other", &changed.iter().map(|(e, t)| (*e, t.as_str())).collect::<Vec<_>>());
    let out = compare(&was, &now).unwrap();
    std::fs::remove_dir_all(was).ok();
    std::fs::remove_dir_all(now).ok();
    out
}

fn line(c: &Change) -> String {
    format!("{} | {} | {} {} | {} -> {}", c.file, c.object, c.what.word(), c.field, c.was, c.now)
}

#[test]
fn equal_projects_give_nothing() {
    assert_eq!(planted("kicad_pcb", "(version 20260206)", "(version 20260206)"), vec![]);
    // Spacing, the order of objects, and how a number is written are not changes.
    let moved = PCB.replacen("(via (at 40 50)", "(via (at 40.000 50.0)", 1).replace("\n  ", " ");
    let at = moved.find("(via").unwrap();
    let end = moved.find("(zone").unwrap();
    let swapped = format!("{}{}{}{}", &moved[..moved.find("(segment").unwrap()], &moved[at..end], &moved[moved.find("(segment").unwrap()..at], &moved[end..]);
    assert_eq!(compare_texts("demo.kicad_pcb", PCB, &swapped).unwrap(), vec![]);
}

#[test]
fn each_kind_of_change_is_found() {
    // (file, text, its replacement, the object, the field, the value after)
    let cases = [
        ("kicad_pcb", "(at 50 50)", "(at 51 50)", "footprint R1", "at", "(at 51 50)"),
        ("kicad_pcb", "(size 1 1.2) (layers \"F.Cu\") (net \"GND\")", "(size 1 1.4) (layers \"F.Cu\") (net \"GND\")", "pad 2", "size", "(size 1 1.4)"),
        ("kicad_pcb", "(width 0.25)", "(width 0.3)", "segment", "width", "(width 0.3)"),
        ("kicad_pcb", "(drill 0.4)", "(drill 0.3)", "via", "drill", "(drill 0.3)"),
        ("kicad_pcb", "(xy 100 100)", "(xy 100 90)", "zone", "polygon/pts/xy", "(xy 100 90)"),
        ("kicad_pcb", "(clearance 0.3)", "(clearance 0.4)", "zone", "connect_pads/clearance", "(clearance 0.4)"),
        ("kicad_pcb", "\"REV A\"", "\"REV B\"", "gr_text", "words", "\"REV B\""),
        ("kicad_pcb", "(thickness 0.15)", "(thickness 0.2)", "gr_text", "effects/font/thickness", "(thickness 0.2)"),
        ("kicad_sch", "\"1k\"", "\"2k\"", "symbol R1", "words", "\"Value\" \"2k\""),
        ("kicad_sch", "(end 1 2)", "(end 1 3)", "symbol demo:R", "rectangle/end", "(end 1 3)"),
        ("kicad_sch", "(xy 20 10)", "(xy 25 10)", "wire", "pts/xy", "(xy 25 10)"),
        ("kicad_sch", "label \"VIN\"", "label \"VOUT\"", "label", "words", "\"VOUT\""),
        ("kicad_dru", "(min 2mm)", "(min 3mm)", "rule hv", "constraint/min", "(min 3mm)"),
        ("kicad_pro", "\"clearance\":0.3", "\"clearance\":0.35", "net_settings/classes[Power]", "clearance", "0.35"),
        ("kicad_pro", "\"min_clearance\":0.15", "\"min_clearance\":0.1", "board/design_settings/rules", "min_clearance", "0.1"),
    ];
    for (ext, from, to, object, field, now) in cases {
        let found = planted(ext, from, to);
        let lines: Vec<String> = found.iter().map(line).collect();
        assert_eq!(found.len(), 1, "{from} -> {to}: {lines:?}");
        let c = &found[0];
        assert_eq!(c.what, What::Changed, "{lines:?}");
        assert!(c.file.ends_with(ext) && c.object.contains(object), "{from}: {lines:?}");
        assert_eq!(c.field, field, "{from}: {lines:?}");
        assert!(c.now.contains(now), "{from}: {lines:?}");
    }
}

#[test]
fn what_is_added_removed_or_given_a_new_id_is_told() {
    let via = "(via (at 40 50) (size 0.8) (drill 0.4) (layers \"F.Cu\" \"B.Cu\") (net \"VIN\") (uuid \"v1\"))";
    let found = planted("kicad_pcb", via, "");
    assert!(found.len() == 1 && found[0].what == What::Removed && found[0].object.starts_with("via"), "{found:?}");
    let found = planted("kicad_pcb", via, &format!("{via} {}", via.replace("40 50", "41 50").replace("v1", "v2")));
    assert!(found.len() == 1 && found[0].what == What::Added && found[0].object.contains("41 50"), "{found:?}");
    // Found again by kind and place: the id is all that differs.
    let found = planted("kicad_pcb", "(uuid \"v1\")", "(uuid \"v9\")");
    assert!(found.len() == 1 && found[0].field == "uuid" && found[0].now.contains("v9"), "{found:?}");
    let found = planted("kicad_pro", ",{\"name\":\"Power\",\"clearance\":0.3,\"track_width\":0.5}", "");
    assert!(found.len() == 1 && found[0].what == What::Removed && found[0].object == "net_settings/classes[Power]", "{found:?}");
}

const BLOCKS: &str = "(design_block_lib_table\n  (version 7)\n  (lib (name \"blocks\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/blocks.kicad_blocks\")(options \"\")(descr \"\")))\n";
const SYM_TABLE: &str = "(sym_lib_table\n  (version 7)\n  (lib (name \"demo\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/demo.kicad_sym\")(options \"\")(descr \"\")))\n";
const FP_TABLE: &str = "(fp_lib_table\n  (version 7)\n  (lib (name \"demo\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/demo.pretty\")(options \"\")(descr \"\")))\n";

#[test]
fn different_library_table_kinds_are_refused() {
    let tables = ["sym-lib-table", "fp-lib-table", "design-block-lib-table"];
    for (i, &a_name) in tables.iter().enumerate() {
        for &b_name in &tables[i + 1..] {
            let (was, now) = (temp_dir("table-was"), temp_dir("table-now"));
            std::fs::write(was.join(a_name), BLOCKS).unwrap();
            std::fs::write(now.join(b_name), BLOCKS).unwrap();
            // A sibling project would turn a fall-through into added or removed files, not an error.
            std::fs::write(was.join("demo.kicad_pro"), PRO).unwrap();
            std::fs::write(now.join("demo.kicad_pro"), PRO).unwrap();
            let said = compare(&was.join(a_name), &now.join(b_name)).unwrap_err();
            assert!(said.contains(a_name) && said.contains(b_name), "{a_name} vs {b_name}: {said}");
            assert!(said.contains("matching tables"), "{a_name} vs {b_name}: {said}");
            std::fs::remove_dir_all(was).ok();
            std::fs::remove_dir_all(now).ok();
        }
    }
}

#[test]
fn each_library_table_kind_is_compared_across_folders() {
    let tables = [
        ("sym-lib-table", SYM_TABLE, "lib demo"),
        ("fp-lib-table", FP_TABLE, "lib demo"),
        ("design-block-lib-table", BLOCKS, "lib blocks"),
    ];
    for (name, text, object) in tables {
        let (was, now) = (temp_dir("table-same-was"), temp_dir("table-same-now"));
        let changed = text.replace("/libs/", "/libs/other-");
        assert_ne!(text, changed.as_str());
        std::fs::write(was.join(name), text).unwrap();
        std::fs::write(now.join(name), changed.as_str()).unwrap();
        let found = compare(&was.join(name), &now.join(name)).unwrap();
        assert_eq!(found.len(), 1, "{name}: {found:?}");
        assert_eq!(
            (found[0].what, found[0].file.as_str(), found[0].object.as_str(), found[0].field.as_str()),
            (What::Changed, name, object, "uri"),
            "{name}: {found:?}"
        );
        std::fs::remove_dir_all(was).ok();
        std::fs::remove_dir_all(now).ok();
    }
}

#[test]
fn boards_are_compared_alone_whatever_they_are_called() {
    let (was, now) = (temp_dir("board-was"), temp_dir("board-now"));
    std::fs::write(was.join("old.kicad_pcb"), PCB).unwrap();
    std::fs::write(now.join("new.kicad_pcb"), PCB.replace("(at 50 50)", "(at 51 50)")).unwrap();
    let found = compare(&was.join("old.kicad_pcb"), &now.join("new.kicad_pcb")).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        (found[0].what, found[0].file.as_str(), found[0].object.as_str(), found[0].field.as_str(), found[0].was.as_str(), found[0].now.as_str()),
        (What::Changed, "old.kicad_pcb", "footprint R1 at 50 50 [f1]", "at", "(at 50 50)", "(at 51 50)"),
        "{found:?}"
    );
    std::fs::remove_dir_all(was).ok();
    std::fs::remove_dir_all(now).ok();
}

#[test]
fn a_design_block_library_table_is_compared() {
    let changed = BLOCKS.replace("/libs/blocks.kicad_blocks", "/libs/other.kicad_blocks");
    let found = compare_texts("design-block-lib-table", BLOCKS, &changed).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    let c = &found[0];
    assert_eq!((c.what, c.object.as_str(), c.field.as_str()), (What::Changed, "lib blocks", "uri"));
    assert!(c.was.contains("blocks.kicad_blocks") && c.now.contains("other.kicad_blocks"), "{c:?}");
    // Table files are compared alone, whatever their folder.
    let was = temp_dir("blocks-was");
    let now = temp_dir("blocks-now");
    std::fs::write(was.join("design-block-lib-table"), BLOCKS).unwrap();
    std::fs::write(now.join("design-block-lib-table"), &changed).unwrap();
    let found = compare(&was.join("design-block-lib-table"), &now.join("design-block-lib-table")).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].what, found[0].file.as_str(), found[0].object.as_str(), found[0].field.as_str()), (What::Changed, "design-block-lib-table", "lib blocks", "uri"));
    std::fs::remove_dir_all(was).ok();
    std::fs::remove_dir_all(now).ok();
}

#[test]
fn a_design_block_library_table_added_or_removed_is_told() {
    let was = project("blocks-was", "demo", &FILES);
    let now = project("blocks-now", "demo", &FILES);
    std::fs::write(now.join("design-block-lib-table"), BLOCKS).unwrap();
    let found = compare(&was, &now).unwrap();
    assert!(found.len() == 1 && found[0].what == What::Added && found[0].file == "design-block-lib-table" && found[0].object == "the file", "{found:?}");
    std::fs::write(was.join("design-block-lib-table"), &BLOCKS.replace("/libs/blocks.kicad_blocks", "/libs/other.kicad_blocks")).unwrap();
    let found = compare(&was, &now).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].what, found[0].file.as_str(), found[0].object.as_str(), found[0].field.as_str()), (What::Changed, "design-block-lib-table", "lib blocks", "uri"));
    std::fs::remove_file(now.join("design-block-lib-table")).unwrap();
    let found = compare(&was, &now).unwrap();
    assert!(found.len() == 1 && found[0].what == What::Removed && found[0].file == "design-block-lib-table" && found[0].object == "the file", "{found:?}");
    std::fs::remove_dir_all(was).ok();
    std::fs::remove_dir_all(now).ok();
}

#[test]
fn a_missing_file_and_a_damaged_one_are_told() {
    let was = project("was", "demo", &FILES);
    let now = project("now", "demo", &FILES[..3]);
    let found = compare(&was, &now).unwrap();
    assert!(found.len() == 1 && found[0].what == What::Removed && found[0].file == "demo.kicad_dru", "{found:?}");
    // Two boards are compared alone, whatever they are called.
    assert_eq!(compare(&was.join("demo.kicad_pcb"), &now.join("demo.kicad_pcb")).unwrap(), vec![]);
    std::fs::write(now.join("demo.kicad_pcb"), "(kicad_pcb (").unwrap();
    let said = compare(&was, &now).unwrap_err();
    assert!(said.contains("demo.kicad_pcb") && said.contains("damaged"), "{said}");
    let said = compare(&was, Path::new("/no/such/project")).unwrap_err();
    assert!(said.contains("is not there"), "{said}");
    std::fs::remove_dir_all(was).ok();
    std::fs::remove_dir_all(now).ok();
}

#[test]
fn files_over_the_size_limit_are_refused_before_reading() {
    let was = project("large-was", "demo", &FILES);
    let now = project("large-now", "demo", &FILES);
    let big = now.join("demo.kicad_pcb");
    let file = std::fs::File::create(&big).unwrap();
    file.set_len((1u64 << 30) + 1).unwrap();
    drop(file);
    let said = compare(&was, &now).unwrap_err();
    assert!(said.contains("demo.kicad_pcb") && said.contains("limit") && said.contains("import again"), "{said}");
    let said = compare(&was.join("demo.kicad_pcb"), &big).unwrap_err();
    assert!(said.contains("demo.kicad_pcb") && said.contains("limit") && said.contains("import again"), "{said}");
    std::fs::remove_dir_all(was).ok();
    std::fs::remove_dir_all(now).ok();
}
