//! A sheet made here under the name of one the Altium project has is exported too (#1164).

use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{export, export_new};
use coppercraft_model::geom::pt;
use coppercraft_model::sch::{Component, Item, Kind, Sheet, Text};
use coppercraft_model::{Id, Project};
use std::path::{Path, PathBuf};

fn item(id: u64, kind: Kind) -> Item {
    Item { id: Id(id), origin: None, style: Default::default(), kind }
}

fn part(id: u64, designator: &str) -> Item {
    item(id, Kind::Component(Component { designator: designator.into(), part: 1, part_count: 1, placement: Default::default(), symbol: Default::default(), lib_ref: "Res".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() }))
}

fn text(id: u64, words: &str) -> Item {
    item(id, Kind::Text(Text { at: pt(25_400_000, 25_400_000), text: words.into(), size: 2_540_000, angle: 0.0, justify: Default::default(), font: Default::default() }))
}

fn top(id: u64, items: Vec<Item>) -> Sheet {
    Sheet { id: Id(id), name: "Top".into(), file: "Top.SchDoc".into(), items: items.into_iter().map(Into::into).collect(), ..Default::default() }
}

/// An Altium project whose one sheet is `A/Top.SchDoc`, with R1.
fn original(name: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    let mut p = Project::new("P");
    p.sheets.push(top(1, vec![part(2, "R1")]).into());
    export_new(&p, dir.path()).unwrap();
    std::fs::create_dir_all(dir.path().join("A")).unwrap();
    std::fs::rename(dir.path().join("Top.SchDoc"), dir.path().join("A/Top.SchDoc")).unwrap();
    let prj = dir.path().join("P.PrjPcb");
    let listed = std::fs::read_to_string(&prj).unwrap().replace("DocumentPath=Top.SchDoc", "DocumentPath=A\\Top.SchDoc");
    assert!(listed.contains("A\\Top.SchDoc"));
    std::fs::write(&prj, listed).unwrap();
    (dir, prj)
}

/// The file, parts and texts of each sheet of the project at `prj`.
fn sheets(prj: &Path) -> Vec<(String, Vec<String>)> {
    import(prj).unwrap().project.sheets.iter().map(|s| {
        let held = s.items.iter().filter_map(|i| match &i.kind { Kind::Component(c) => Some(c.designator.clone()), Kind::Text(t) => Some(t.text.clone()), _ => None });
        (s.file.clone(), held.collect())
    }).collect()
}

#[test]
fn a_sheet_whose_name_is_taken_is_written_under_a_free_one() {
    for (name, added, held) in [("parts", part(900, "R77"), "R77"), ("text", text(900, "only words"), "only words")] {
        // Also when the new sheet was moved before the imported one.
        for first in [false, true] {
            let (dir, prj) = original(&format!("{name}-{first}"));
            let mut p = import(&prj).unwrap().project;
            p.sheets.insert(usize::from(!first), top(800, vec![added.clone()]).into());
            let out = dir.path().join("out");
            let r = export(&p, &prj, &out).unwrap();
            assert_eq!(r.files, ["P.PrjPcb", "A/Top.SchDoc", "Top_2.SchDoc"], "{name}");
            assert!(r.unwritten.is_empty() && r.warnings.iter().any(|w| w.starts_with("Top_2.SchDoc: this is the sheet Top made in CopperCraft")), "{r:?}");
            assert_eq!(std::fs::read(out.join("A/Top.SchDoc")).unwrap(), std::fs::read(dir.path().join("A/Top.SchDoc")).unwrap(), "the original sheet was not edited");
            assert_eq!(sheets(&out.join("P.PrjPcb")), [("Top.SchDoc".to_string(), vec!["R1".to_string()]), ("Top_2.SchDoc".to_string(), vec![held.to_string()])], "{name}");
        }
    }
}

#[test]
fn an_export_of_one_document_names_each_sheet_it_leaves_out() {
    let (dir, _) = original("lone");
    let src = dir.path().join("A/Top.SchDoc");
    let mut p = import(&src).unwrap().project;
    p.sheets.push(top(800, vec![text(900, "only words")]).into());
    p.sheets.push(Sheet { name: "Notes".into(), file: "Notes.SchDoc".into(), ..top(801, vec![text(901, "more")]) }.into());
    let r = export(&p, &src, &dir.path().join("out")).unwrap();
    assert_eq!(r.files, ["Top.SchDoc"]);
    assert_eq!(r.unwritten.iter().map(|u| u.object.as_str()).collect::<Vec<_>>(), ["sheet Top", "sheet Notes"]);
}
