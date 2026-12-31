//! Settings, custom rules and a board of four layers for the small project.

pub const PRO: &str = r#"{
  "board": {
    "design_settings": {
      "defaults": { "copper_line_width": 0.2 },
      "rule_severities": {
        "clearance": "error",
        "silk_overlap": "ignore"
      },
      "rules": {
        "min_clearance": 0.0,
        "min_copper_edge_clearance": 0.5,
        "min_hole_to_hole": 0.25,
        "min_resolved_spokes": 2,
        "min_silk_clearance": 0.0,
        "min_through_hole_diameter": 0.3,
        "min_track_width": 0.150,
        "min_via_annular_width": 0.1,
        "min_via_diameter": 0.5
      }
    }
  },
  "meta": {
    "filename": "small.kicad_pro",
    "version": 3
  },
  "net_settings": {
    "classes": [
      {
        "clearance": 0.2,
        "name": "Default",
        "priority": 2147483647,
        "track_width": 0.25,
        "via_diameter": 0.6,
        "via_drill": 0.3,
        "wire_width": 6
      },
      {
        "clearance": 0.4,
        "name": "Power",
        "pcb_color": "rgba(0, 0, 0, 0.000)",
        "priority": 0,
        "track_width": 0.5
      }
    ],
    "meta": {
      "version": 5
    },
    "netclass_assignments": null,
    "netclass_patterns": [
      {
        "netclass": "Power",
        "pattern": "GND"
      }
    ]
  },
  "unknown":   [1, 2.50]
}
"#;

pub const DRU: &str = r#"(version 1)
# the supply is wide

(rule "wide"
 # like this
	(condition "A.hasNetclass('Power')")
	(constraint track_width (min 0.3mm) (opt 0.6mm)))

(rule "no vias here"
	(condition "A.intersectsArea('x')")
	(constraint disallow via))

(rule "apart"
	(severity warning)
	(condition "A.NetName == 'GND' && B.NetName == '/A'")
	(constraint clearance (min 0.35mm)))
"#;

/// Four layers, as KiCad has them.
pub fn four() -> String {
    let ply = |n: u32, of: &str, t: &str| format!("\t\t\t(layer \"dielectric {n}\"\n\t\t\t\t(type \"{of}\")\n\t\t\t\t(thickness {t})\n\t\t\t\t(material \"FR4\")\n\t\t\t\t(epsilon_r 4.5)\n\t\t\t\t(loss_tangent 0.02)\n\t\t\t)\n");
    let copper = |n: &str| format!("\t\t\t(layer \"{n}\"\n\t\t\t\t(type \"copper\")\n\t\t\t\t(thickness 0.035)\n\t\t\t)\n");
    let mask = |s: &str, n: &str| format!("\t\t\t(layer \"{s}.Mask\"\n\t\t\t\t(type \"{n} Solder Mask\")\n\t\t\t\t(color \"Green\")\n\t\t\t\t(thickness 0.01)\n\t\t\t)\n");
    let silk = |s: &str, n: &str| format!("\t\t\t(layer \"{s}.SilkS\"\n\t\t\t\t(type \"{n} Silk Screen\")\n\t\t\t\t(color \"White\")\n\t\t\t)\n");
    let rows = [silk("F", "Top"), mask("F", "Top"), copper("F.Cu"), ply(1, "prepreg", "0.1"), copper("In1.Cu"), ply(2, "core", "1.24"), copper("In2.Cu"), ply(3, "prepreg", "0.1"), copper("B.Cu"), mask("B", "Bottom"), silk("B", "Bottom")].concat();
    super::small::board()
        .replace("\t\t(0 \"F.Cu\" signal)\n", "\t\t(0 \"F.Cu\" signal)\n\t\t(4 \"In1.Cu\" power)\n\t\t(6 \"In2.Cu\" signal \"Inner\")\n")
        .replace("\t(setup\n", &format!("\t(setup\n\t\t(stackup\n{rows}\t\t\t(copper_finish \"ENIG\")\n\t\t\t(dielectric_constraints no)\n\t\t)\n"))
}
