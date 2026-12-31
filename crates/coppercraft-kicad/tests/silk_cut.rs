//! An imported KiCad board follows its saved plot setting for cutting silk at solder mask openings.

mod common;
#[path = "common/case.rs"]
mod case;
#[path = "common/small.rs"]
mod small;

use case::Case;
use common::temp_dir;
use coppercraft_gerber::{Options, silk_cuts, silk_warnings};
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::save_into;
use coppercraft_model::pcb::Kind;
use std::collections::HashMap;

const HEAD: &str = "(kicad_pcb (version 20260206) (generator \"test\") (generator_version \"10.0\") (general (thickness 1.6)) (paper \"A4\")\n(layers (0 \"F.Cu\" signal) (1 \"F.Mask\" user) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user) (7 \"B.SilkS\" user) (25 \"Edge.Cuts\" user))\n";

/// A board whose silk line crosses a pad's mask opening, with `subtractmaskfromsilk` as given.
fn board(setting: Option<&str>) -> String {
    let params = setting.map(|v| format!(" (pcbplotparams (subtractmaskfromsilk {v}))")).unwrap_or_default();
    format!(
        "{HEAD}(setup (pad_to_mask_clearance 0){params})\n\
(gr_rect (start 0 0) (end 30 20) (stroke (width 0.1) (type solid)) (fill no) (layer \"Edge.Cuts\") (uuid \"00000000-0000-4000-8000-00000000000e\"))\n\
(footprint \"t:R\" (layer \"F.Cu\") (uuid \"00000000-0000-4000-8000-000000000001\") (at 10 10)\n\
 (property \"Reference\" \"R1\" (at 0 0) (layer \"F.SilkS\") (uuid \"00000000-0000-4000-8000-000000000002\") (effects (font (size 1 1) (thickness 0.15))))\n\
 (fp_line (start -2 0) (end 2 0) (stroke (width 0.1) (type solid)) (layer \"F.SilkS\") (uuid \"00000000-0000-4000-8000-000000000003\"))\n\
 (pad \"1\" smd rect (at 0 0) (size 2 2) (layers \"F.Cu\" \"F.Mask\") (uuid \"00000000-0000-4000-8000-000000000004\")))\n\
(embedded_fonts no))\n"
    )
}

#[test]
fn an_imported_board_follows_subtractmaskfromsilk() {
    for (setting, cut) in [(Some("yes"), true), (Some("no"), false), (None, false)] {
        let dir = temp_dir("silk-import");
        let file = dir.join("b.kicad_pcb");
        std::fs::write(&file, board(setting)).unwrap();
        let imported = import_project(&file).unwrap();
        let b = &imported.project.boards[0];
        assert_eq!(!b.silk_over_mask, cut, "{setting:?}");
        let files: HashMap<_, _> = coppercraft_gerber::render(b, &Options::default()).into_iter().collect();
        let legend = files.iter().find(|(name, _)| name.contains("F_Silkscreen")).unwrap().1;
        assert_eq!(legend.contains("%LPC*%"), cut, "{setting:?}");
        assert_eq!(!silk_cuts(b, &Options::default()).is_empty(), cut, "{setting:?}");
        assert_eq!(!silk_warnings(b, &Options::default()).is_empty(), cut, "{setting:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Exporting a board writes whether it cuts silk at mask openings, and importing it back keeps that.
#[test]
fn an_exported_board_writes_subtractmaskfromsilk_and_reimports_with_it() {
    for (keep, value) in [(false, "yes"), (true, "no")] {
        let dir = temp_dir("silk-export");
        let from = small::project(&dir.join("from"));
        let mut p = import_project(&from).unwrap().project;
        p.boards[0].silk_over_mask = keep;
        let out = dir.join("out");
        let files = coppercraft_kicad::write_project(&p, &out, "small").unwrap();
        let text = std::fs::read_to_string(&files.boards[0]).unwrap();
        assert!(text.contains(&format!("(subtractmaskfromsilk {value})")), "{keep}: {text}");
        let again = import_project(&out.join("small.kicad_pro")).unwrap();
        assert_eq!(again.project.boards[0].silk_over_mask, keep, "{keep}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Saving a changed silk setting writes it and keeps the other plot settings of the KiCad board.
#[test]
fn saving_a_changed_silk_setting_keeps_other_plot_settings() {
    for (was, keep, value) in [("no", false, "yes"), ("yes", true, "no")] {
        let plot = format!("(pcbplotparams (subtractmaskfromsilk {was}) (viasonmask yes) (plot_on_all_layers_selection 0))");
        let text = small::board().replacen("(pad_to_mask_clearance 0)", &format!("(pad_to_mask_clearance 0) {plot}"), 1);
        let mut c = Case::of(&text);
        c.board().silk_over_mask = keep;
        let out = c.dir.join("out");
        let saved = save_into(&c.p, &c.from, &c.read, &out).unwrap();
        assert_eq!(saved.changed, ["small.kicad_pcb"]);
        let file = std::fs::read_to_string(out.join("small.kicad_pcb")).unwrap();
        assert!(file.contains(&format!("(subtractmaskfromsilk {value})")), "{keep}: {file}");
        assert!(file.contains("(viasonmask yes)") && file.contains("(plot_on_all_layers_selection 0)"), "{file}");
        let again = import_project(&out.join("small.kicad_pro")).unwrap();
        assert_eq!(again.project.boards[0].silk_over_mask, keep, "{keep}");
        std::fs::remove_dir_all(&c.dir).unwrap();
    }
}

/// Saving an edit back into the KiCad board keeps `subtractmaskfromsilk` as the file had it.
#[test]
fn saving_back_keeps_subtractmaskfromsilk_as_it_was() {
    for setting in [Some("yes"), Some("no"), None] {
        let add = setting.map(|v| format!(" (pcbplotparams (subtractmaskfromsilk {v}))")).unwrap_or_default();
        let text = small::board().replacen("(pad_to_mask_clearance 0)", &format!("(pad_to_mask_clearance 0){add}"), 1);
        let mut c = Case::of(&text);
        let track = c.board().items.iter_mut().find(|i| i.origin.as_ref().is_some_and(|o| o.stream == small::uid(6))).unwrap();
        let Kind::Track { width, .. } = &mut track.kind else { panic!("track 6") };
        *width = 350_000;
        let out = c.dir.join("out");
        let saved = save_into(&c.p, &c.from, &c.read, &out).unwrap();
        assert_eq!(saved.changed, ["small.kicad_pcb"]);
        let file = std::fs::read_to_string(out.join("small.kicad_pcb")).unwrap();
        match setting {
            Some(v) => assert!(file.contains(&format!("(subtractmaskfromsilk {v})")), "{setting:?}: {file}"),
            None => assert!(!file.contains("subtractmaskfromsilk"), "{file}"),
        }
        let again = import_project(&out.join("small.kicad_pro")).unwrap();
        assert_eq!(again.project.boards[0].silk_over_mask, setting != Some("yes"), "{setting:?}");
        std::fs::remove_dir_all(&c.dir).unwrap();
    }
}
