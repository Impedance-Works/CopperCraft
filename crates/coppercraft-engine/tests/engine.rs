//! Every engine integration test, as one test program. Each file beside this one is a module of it,
//! so a change to the engine links one program and not fifty.
//!
//!   cargo test -p coppercraft-engine --test engine            all of them
//!   cargo test -p coppercraft-engine --test engine route::    one file's tests
//!
//! A new test file needs its `mod` line here; `every_test_file_is_listed` fails until it has one.
//! A test that must own the whole process (it changes the working folder, say) gets its own
//! `[[test]]` in Cargo.toml instead, as `release` has.

mod add_existing;
mod altium_free_pads;
mod altium_from_scratch;
mod altium_kept_copies;
mod altium_library_after_roundtrip;
mod altium_originals;
mod altium_plane_gaps;
mod altium_public_library;
mod altium_sendback;
mod altium_sheet_unit;
mod altium_teardrops;
mod altium_usb_hub;
mod altium_writeback_warnings;
mod bad_input_board_edit;
mod bad_input_library;
mod bad_input_pcb_place;
mod bare_copper;
mod blind_drill;
mod board_lines;
mod board_matches;
mod board_planning;
mod body_clearance;
mod bom_rows;
mod ch340c_pins;
mod channels;
mod check_stale_pours;
mod choose_footprint;
mod cm5_placement;
mod component_classes;
mod connector_symbols;
mod contribute;
mod convert_parity;
mod copper_text;
mod diff_pair;
mod diff_pair_crossed;
mod discard_changes;
mod dot_text;
mod drag_needed;
mod drag_rare_faults;
mod drag_pair_bumps;
mod drag_pair_rules;
mod drag_pair_vias;
mod drag_round_corners;
mod drawing;
mod drawing_style;
mod drc_report;
mod edit_builtin_footprint;
mod effects;
mod lock_copper;
mod stale_note;
mod stale_selection;
mod unknown_options;
mod erc_options;
mod example_sheets;
mod examples_ready;
mod failed_save;
mod footprint_bottom;
mod footprint_cutout;
mod footprints;
mod generic_parts;
mod harness_types;
mod hierarchy;
mod hole_keepout;
mod inline_parts;
mod kept_import_warnings;
mod logo_part;
mod missing_buttons;
mod missing_file;
mod models_3d;
mod import_footprint;
mod model_paths;
mod mpns;
mod no_footprint;
mod npth_connect;
mod npth_copper;
mod open_nets_export;
mod overwrite_keeps;
mod pair_boards;
mod pair_copper;
mod pair_find;
mod pair_random;
mod panel_rules;
mod part_create_warnings;
mod part_items;
mod part_keys;
mod part_params;
mod part_text;
mod parts_without_pins;
mod pin_pad_case;
mod pin_table;
mod plane_stack;
mod project_files;
mod project_lib;
mod props_leftovers;
mod recover;
mod remove_document;
mod replace_keeps;
mod replace_swaps;
mod resize;
mod route;
mod route_pours;
mod route_replay;
mod rp2040_min;
mod rules;
mod same_name_footprints;
mod typed_pads;
mod save_as;
mod sch_edit_bad_input;
mod sch_place_bad_input;
mod select;
mod set_package;
mod sharing;
mod sheet_special_texts;
mod sheet_sync;
mod silk_tidy;
mod silkscreen_name;
mod spread;
mod stale_export;
mod stale_fills;
mod stale_order_fields;
mod stitch;
mod stitch_area;
mod support;
mod symbol_editor;
mod teardrop_more;
mod teardrop_timing;
mod temp_project;
mod text_box_wrap;
mod tune_corners;
mod tune_inter_pair_gap;
mod tune_interactive;
mod tune_joints;
mod trombone_bends;
mod tuning_apply;
mod tuning_auto;
mod tuning_bends;
mod tuning_group_rounding;
mod tuning_hair;
mod tuning_inter;
mod tuning_limits;
mod tuning_patterns;
mod tuning_redraw;
mod tuning_restyle;
mod tuning_slide;
mod tuning_suggest;
mod turn_symbols;
mod two_net_classes;
mod undo_rounds;
mod update_links;
mod usb_4layer;
mod usb_hub;
mod variant_findings;
mod variant_flags;
mod variant_identity;
mod variants;
mod vcs;

/// Test programs with their own `[[test]]` entry in Cargo.toml.
const OWN_PROGRAM: &[&str] = &["release"];

#[test]
fn every_test_file_is_listed() {
    let listed = include_str!("engine.rs");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        let path = entry.path();
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        if path.extension().is_some_and(|e| e == "rs") && name != "engine" && !OWN_PROGRAM.contains(&name) && !listed.contains(&format!("\nmod {name};\n")) {
            missing.push(name.to_string());
        }
    }
    assert!(missing.is_empty(), "tests/{{{}}}.rs never run: add `mod <name>;` for each to crates/coppercraft-engine/tests/engine.rs", missing.join(","));
}
