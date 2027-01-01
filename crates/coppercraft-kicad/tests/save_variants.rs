//! Saving into a KiCad project leaves the variants it did not change as they were written.

mod common;
#[path = "common/page.rs"]
mod page;
#[path = "common/sheets.rs"]
mod sheets;

use common::temp_dir;
use coppercraft_model::geom::mm;
use coppercraft_model::variant::PartRef;
use coppercraft_model::{Param, Project};
use sheets::{Edited, edited, part};
use std::path::{Path, PathBuf};

/// A copy of the shunt project in `dir`, each of its files changed by `change`.
fn shunt(dir: &Path, change: impl Fn(&str, String) -> String) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/shunt");
    std::fs::create_dir_all(dir.join("ShuntParts.pretty")).unwrap();
    for name in ["Shunt.kicad_pcb", "Shunt.kicad_sch", "Shunt.kicad_pro", "ShuntParts.kicad_sym", "fp-lib-table", "sym-lib-table"] {
        let text = std::fs::read_to_string(from.join(name)).unwrap();
        std::fs::write(dir.join(name), change(name, text)).unwrap();
    }
    for f in std::fs::read_dir(from.join("ShuntParts.pretty")).unwrap() {
        let f = f.unwrap();
        std::fs::copy(f.path(), dir.join("ShuntParts.pretty").join(f.file_name())).unwrap();
    }
    dir.join("Shunt.kicad_pro")
}

/// The variant nodes of the file, as written.
fn nodes(path: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap();
    text.match_indices("(variant")
        .filter(|(i, _)| !text[*i + 8..].starts_with('s'))
        .map(|(i, _)| {
            let mut depth = 0;
            let end = text[i..].char_indices().find(|(_, c)| {
                depth += match c { '(' => 1, ')' => -1, _ => 0 };
                depth == 0
            });
            text[i..=i + end.unwrap().0].to_string()
        })
        .collect()
}

/// Change the value of `name` and move its footprint: nothing a variant says.
fn unrelated(p: &mut Project, name: &str) {
    part(p, name).params.iter_mut().find(|q| q.name == "Value").unwrap().value = "5k6".into();
    let b = &mut *p.boards[0];
    b.components.iter_mut().find(|c| c.designator == name).map(|c| c.placement.at.x += mm(0.5)).unwrap();
}

/// The variant nodes of the board and the sheet before and after.
fn both(from: &Path, e: &Edited) -> [[Vec<String>; 2]; 2] {
    ["Shunt.kicad_pcb", "Shunt.kicad_sch"].map(|f| [nodes(&from.with_file_name(f)), nodes(&e.pro.with_file_name(f))])
}

/// Make an edit that no variant cares about in the shunt project, its files changed by `change`:
/// the variants stay as written.
fn stays(dir: &str, change: impl Fn(&str, String) -> String) {
    let dir = temp_dir(dir);
    let from = shunt(&dir.join("old"), change);
    let e = edited(&from, &dir.join("new"), |p| unrelated(p, "R1")).unwrap();
    for [was, now] in both(&from, &e) {
        assert!(!was.is_empty());
        assert_eq!(now, was);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_unrelated_edit_leaves_the_variants_as_written() {
    stays("variants-kept", |_, text| text);
}

#[test]
fn a_part_the_variant_puts_back_stays_so() {
    stays("variants-back", |name, text| match name {
        "Shunt.kicad_pcb" => text
            .replacen("(attr smd)", "(attr smd exclude_from_bom)", 1)
            .replacen("(exclude_from_pos_files yes)", "(exclude_from_pos_files yes) (dnp no) (exclude_from_bom no)", 1),
        _ => text,
    });
}

#[test]
fn a_variable_in_a_variant_field_stays() {
    stays("variants-variable", |name, text| match name {
        "Shunt.kicad_pcb" | "Shunt.kicad_sch" => text.replacen("(value \"2k2\")", "(value \"${Reference}-2k2\")", 1),
        _ => text,
    });
}

#[test]
fn a_changed_flag_changes_only_its_node() {
    let dir = temp_dir("variants-one");
    let from = shunt(&dir.join("old"), |_, text| text);
    let e = edited(&from, &dir.join("new"), |p| {
        p.variants.iter_mut().find(|v| v.name == "Bench").unwrap().not_fitted.push(PartRef::Legacy("R1".into()));
    })
    .unwrap();
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    for [was, mut now] in both(&from, &e) {
        for n in &was {
            now.remove(now.iter().position(|x| x == n).unwrap_or_else(|| panic!("{n} changed")));
        }
        assert_eq!(now.len(), 1, "{now:?}");
        assert!(now[0].contains("Bench") && now[0].contains("(dnp yes)"), "{now:?}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn flags_of_a_sheet_are_not_copied_to_its_parts() {
    let dir = temp_dir("variants-sheet");
    let from = sheets::project(&dir.join("old"));
    let top = from.with_file_name("p.kicad_sch");
    let text = std::fs::read_to_string(&top).unwrap();
    let root = text.split("(uuid \"").nth(1).unwrap().split('"').next().unwrap();
    let lite = format!("(instances (project \"p\" (path \"/{root}\" (page \"2\") (variant (name \"Lite\") (dnp yes) (in_bom no) (in_pos_files no))))) (property \"Sheetname\" \"One\"");
    std::fs::write(&top, text.replacen("(property \"Sheetname\" \"One\"", &lite, 1)).unwrap();
    let e = edited(&from, &dir.join("new"), |p| {
        part(p, "R10").params.push(Param { name: "MPN".into(), value: "x1".into() });
    })
    .unwrap();
    assert_eq!(e.saved.changed.len(), 1, "{:?}", e.saved.changed);
    assert_eq!(nodes(&e.pro.with_file_name("sub/ch.kicad_sch")), Vec::<String>::new());
    assert_eq!(nodes(&e.pro.with_file_name("p.kicad_sch")), nodes(&top));
    std::fs::remove_dir_all(dir).unwrap();
}

/// The instance block of a sheet symbol below `path` with what variant V says of it.
fn instance(path: &str, says: &str) -> String {
    format!("(instances (project \"p\" (path \"{path}\" (page \"2\") (variant (name \"V\") {says}))))")
}

#[test]
fn a_variant_leaves_a_part_out_if_any_level_does_and_says_when_it_puts_one_back() {
    let dir = temp_dir("variants-levels");
    let (mut top, mut mid, mut leaf) = (page::Page::new(), page::Page::new(), page::Page::new());
    let root = format!("/{}", top.id);
    let m = top.sheet("M", "mid.kicad_sch", (30.0, 10.0), &instance(&root, "(in_bom no) (dnp yes) (on_board no)"), &[]);
    let below = format!("{root}/{m}");
    let l = mid.sheet("L", "leaf.kicad_sch", (30.0, 10.0), &instance(&below, "(in_bom yes) (in_pos_files no)"), &[]);
    // R1: both the inner sheet and the part say in, the outer sheet says out.
    leaf.part("R", (10.0, 11.0), 1, "", &[(&format!("{below}/{l}"), "R1", "(variant (name \"V\") (dnp no) (in_bom yes) (in_pos_files yes))")]);
    // R2: out of the BOM in the design, put back by the variant.
    top.part("R", (10.0, 21.0), 1, "(in_bom no)", &[(&root, "R2", "(variant (name \"V\") (in_bom yes))")]);
    std::fs::create_dir_all(&dir).unwrap();
    for (page, file) in [(&top, "p.kicad_sch"), (&mid, "mid.kicad_sch"), (&leaf, "leaf.kicad_sch")] {
        page.save(&dir.join(file), &sheets::library());
    }
    std::fs::write(dir.join("p.kicad_pro"), "{}").unwrap();
    let got = coppercraft_kicad::project::import_project(&dir.join("p.kicad_pro")).unwrap();
    let v = got.project.variants.iter().find(|v| v.name == "V").unwrap();
    let names = |list: &[PartRef]| list.iter().map(|r| r.was().to_string()).collect::<Vec<_>>();
    assert_eq!((names(&v.not_in_bom), names(&v.not_in_pos_files)), (vec!["R1".to_string()], vec!["R1".to_string()]));
    // The outer sheet's "not fitted" wins over the part; its word on the board counts for nothing.
    assert_eq!((names(&v.not_fitted), names(&v.not_on_board)), (vec!["R1".to_string()], vec![]));
    let told: Vec<&String> = got.warnings.iter().filter(|w| w.contains("puts a part back")).collect();
    assert!(told.len() == 1 && told[0].contains("R2") && !told[0].contains("R1"), "{:?}", got.warnings);
    std::fs::remove_dir_all(dir).unwrap();
}
