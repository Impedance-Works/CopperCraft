//! A rule area's footprint setting is not part of a design here, so a save leaves it as the file
//! has it.

mod common;
#[path = "common/small.rs"]
mod small;

use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::save_into;
use coppercraft_model::pcb::{Kind, RegionKind};

fn zone(n: u32, tracks: &str, footprints: &str) -> String {
    format!(
        "\t(zone\n\t\t(net 0)\n\t\t(net_name \"\")\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(hatch edge 0.5)\n\t\t(connect_pads\n\t\t\t(clearance 0)\n\t\t)\n\t\t(min_thickness 0.25)\n\t\t(keepout\n\t\t\t(tracks {tracks})\n\t\t\t(vias allowed)\n\t\t\t(pads allowed)\n\t\t\t(copperpour allowed)\n\t\t\t(footprints {footprints})\n\t\t)\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 120 120) (xy 124 120) (xy 124 124) (xy 120 124)\n\t\t\t)\n\t\t)\n\t)\n",
        small::uid(n)
    )
}

#[test]
fn a_moved_rule_area_keeps_its_footprint_setting() {
    for footprints in ["not_allowed", "allowed"] {
        let dir = temp_dir(&format!("keepout-{footprints}"));
        let from = small::project(&dir);
        let board = std::fs::read_to_string(&from.with_extension("kicad_pcb")).unwrap();
        let end = board.rfind(')').unwrap();
        std::fs::write(from.with_extension("kicad_pcb"), format!("{}{}{})\n", &board[..end], zone(900, "not_allowed", footprints), zone(901, "allowed", "not_allowed"))).unwrap();

        let imported = import_project(&from).unwrap();
        // The area that forbids parts alone is not in the design, and the import says so.
        assert!(imported.warnings.iter().any(|w| w.contains("keeps out only footprints is not in this design")), "{:?}", imported.warnings);
        let mut p = imported.project;
        let mut moved = 0;
        for it in &mut p.boards[0].items {
            if let Kind::Region { polygon, kind: RegionKind::KeepOut, .. } = &mut it.kind {
                polygon.outline.iter_mut().for_each(|q| q.x += 1_000_000);
                moved += 1;
            }
        }
        assert_eq!(moved, 1);
        save_into(&p, &from, &imported.read, &dir.join("out")).unwrap();
        let saved = std::fs::read_to_string(dir.join("out/small.kicad_pcb")).unwrap();
        assert!(saved.contains("(xy 121 120)"), "{saved}");
        assert!(saved.contains(&format!("(tracks not_allowed)\n\t\t\t(vias allowed)\n\t\t\t(pads allowed)\n\t\t\t(copperpour allowed)\n\t\t\t(footprints {footprints})")), "{saved}");
        // The other one is as it was, to the byte.
        assert!(saved.contains(&zone(901, "allowed", "not_allowed")), "{saved}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
