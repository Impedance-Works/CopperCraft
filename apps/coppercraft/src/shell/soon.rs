//! Built or soon: every command in the UI data is one or the other. A soon item is drawn greyed
//! with a "Soon" pill and, when invoked, says so in Messages instead of doing nothing. A release
//! leaves the soon items out ([`shown`]).

use coppercraft_keymap::Context;
use coppercraft_update::Channel;
use egui::{Align2, Color32, FontId, Rect, Response, Sense, Ui, vec2};
use solidcraft_theme::Tokens;

/// Commands the shell carries out today. Add an id here when its handler lands in `dispatch`.
pub const BUILT: &[&str] = &[
    "app.search_tools",
    "view.2d_layout_mode",
    "view.3d_layout_mode",
    "view.board_planning_mode",
    "pcb.design.board_shape.define_split_line",
    "pcb.design.board_shape.move_board_shape",
    "pcb.board.split_line.remove",
    "view.3d_top_view",
    "view.flip_board",
    "app.export.altium",
    "help.about",
    "help.report_bug",
    "help.request_feature",
    "app.smart_pdf",
    "app.new.output_job_file",
    "project.add_new_to_project.output_job_file",
    "template.outjob.jlcpcb",
    "template.outjob.pcbway",
    "template.outjob.custom",
    "template.rules.jlcpcb_2layer",
    "template.rules.pcbway_2layer",
    "design.make_part",
    "sch.move.move",
    "sch.move.drag",
    "sch.move.selection",
    "edit.move.move_selection",
    "edit.move.move",
    "view.toggle_units",
    "view.fit_document",
    "view.zoom_fit",
    "view.fit_board",
    "view.zoom_in",
    "view.zoom_out",
    "pcb.layer.next_signal",
    "view.panel.projects",
    "view.panel.properties",
    "view.panel.messages",
    "view.panel.agents",
    "view.panel.log",
    "view.workspace_panels.reset_panel_layout",
    "app.exit",
    "app.cancel",
    "window.next_document",
    "window.previous_document",
    "window.close_document",
    "window.close_all_documents",
    "edit.undo",
    "edit.redo",
    "sch.tools.annotate",
    "sch.tools.annotate_schematic_quietly",
    "sch.design.update_pcb",
    "pcb.design.update_schematics_in_project",
    "pcb.design.import_changes",
    "app.new.project",
    "app.new.schematic",
    "app.new.pcb",
    "app.home",
    "app.preferences",
    "sch.tools.schematic_preferences",
    "app.open",
    "app.open_project",
    "app.import.altium_library",
    "app.import.kicad_library",
    "app.import.kicad_folders",
    "app.save",
    "app.save_as",
    "app.save_all",
    "app.save_project",
    "app.save_project_as",
    "app.export.gerber_files",
    "sch.place.wire",
    "sch.place.net_label",
    "sch.place.power_port",
    "sch.place.power.gnd",
    "sch.place.power.vcc",
    "sch.place.power.plus_12",
    "sch.place.power.plus_5",
    "sch.place.power.plus_3v3",
    "sch.place.power.minus_5",
    "sch.place.power.arrow",
    "sch.place.power.bar",
    "sch.place.power.wave",
    "sch.place.power.circle",
    "sch.place.power.signal_ground",
    "sch.place.power.earth",

    "sch.place.part",
    "sch.place.manual_junction",
    "sch.place.signal_harness",
    "sch.place.harness_connector",
    "sch.place.harness_entry",
    "sch.place.directives.no_erc",
    "sch.place.directives.specific_no_erc",
    "sch.place.directives.parameter_set",
    "sch.place.directives.compile_mask",
    "sch.place.directives.blanket",
    "sch.tools.find_component",
    "sch.tools.annotation.number_schematic_sheets",
    "sch.tools.footprint_manager",
    "sch.tools.update_from_libraries",
    "sch.tools.component_rule_check",
    "sch.component.replace",
    "sch.tools.swap_parts",
    "sch.tools.reset_unique_identifiers",
    "sch.design.make_schematic_library",
    "sch.tools.component_management",
    "sch.tools.generate_footprint_report",
    "sch.tools.supplier_links",
    "sch.design.browse_library",
    "sch.design.generate_schematic_library",
    "sch.design.import_library",
    "window.tile",
    "window.tile_horizontally",
    "window.tile_vertically",
    "window.cascade",
    "window.arrange_all_windows_horizontally",
    "window.arrange_all_windows_vertically",
    "window.close_documents",
    "sch.tools.set_net_class",
    "sch.tools.net_color_override",
    "sch.tools.set_net_color",
    "sch.tools.mark_differential_pair_nets",
    "sch.design.design_rules",
    "sch.design.netlist_for_project.protel",
    "sch.design.netlist_for_document.protel",
    "sch.design.simulate.generate_netlist",
    "sch.place.directives.differential_pair",
    "sch.place.off_sheet_connector",
    "sch.place.drawing_tools.elliptical_arc",
    "sch.place.drawing_tools.line",
    "sch.place.drawing_tools.rectangle",
    "sch.place.drawing_tools.rounded_rectangle",
    "sch.place.drawing_tools.arc",
    "sch.place.drawing_tools.full_circle",
    "sch.place.drawing_tools.ellipse",
    "sch.place.drawing_tools.polygon",
    "sch.place.drawing_tools.bezier",
    "sch.place.drawing_tools.graphic",
    "sch.place.drawing_tools.text_frame",
    "sch.place.drawing_tools.note",
    "sch.place.text_frame",
    "sch.place.note",
    "sch.place.port",
    "sch.place.sheet_symbol",
    "sch.place.sheet_entry",
    "sch.place.bus",
    "sch.place.bus_entry",
    "sch.place.text",
    "sch.design.synchronize_sheet_entries_and_ports",
    "sch.place.add_sheet_from_file",
    "sch.place.device_sheet_symbol",
    "sch.design.update_schematics_in_sheet",
    "reports.port_cross_reference.add_to_sheet",
    "reports.port_cross_reference.remove_from_sheet",
    "sch.design.navigate_hierarchy.up_down_hierarchy",
    "sch.design.navigate_hierarchy.up_hierarchy",
    "sch.design.navigate_hierarchy.down_hierarchy",
    "edit.break_wire",
    "sch.labels.tidy",
    "edit.select.inside_area",
    "edit.select.outside_area",
    "edit.select.touching_rectangle",
    "edit.select.touching_line",
    "edit.select.connection",
    "edit.select.toggle_selection",
    "edit.deselect.inside_area",
    "edit.deselect.outside_area",
    "edit.deselect.touching_rectangle",
    "edit.deselect.touching_line",
    "edit.deselect.toggle_selection",
    "edit.move.drag",
    "edit.move.rotate_selection_clockwise",
    "edit.move.bring_to_front",
    "edit.move.send_to_back",
    "view.show_hidden_pins",
    "view.show_hidden_fields",
    "view.show_net_colors",
    "view.show_parameters",
    "view.compile_mask",
    "view.show_differential_pair_identifiers",
    "sch.tools.annotation.force_annotate_all_schematics",
    "sch.tools.reset_schematic_designators",
    "sch.place.directives.net_class",
    "app.print",
    "app.print_preview",
    "app.page_setup",
    "sch.tools.select_pcb_components",
    "pcb.route.interactive",
    "pcb.place.line",
    "pcb.place.rectangle",
    "pcb.place.via",
    "edit.rotate",
    "edit.delete",
    "edit.copy",
    "edit.cut",
    "edit.paste",
    "edit.smart_paste",
    "edit.paste_array",
    "edit.paste_special",
    "pcb.tools.teardrops",
    "pcb.place.dimension",
    "pcb.place.dimension.linear_dimension_quick",
    "pcb.place.dimension.angular_dimension",
    "pcb.place.dimension.radial_dimension",
    "pcb.place.dimension.aligned_dimension",
    "pcb.place.dimension.diameter_dimension",
    "pcb.place.dimension.leader_dimension",
    "pcb.place.dimension.baseline_dimension",
    "pcb.place.dimension.datum_dimension",
    "pcb.place.dimension.ordinate_dimension",
    "pcb.place.dimension.center_dimension",
    "pcb.place.dimension.angular",
    "pcb.place.dimension.radial",
    "pcb.place.dimension.leader",
    "pcb.place.dimension.baseline",
    "pcb.place.dimension.datum",
    "pcb.place.dimension.ordinate",
    "pcb.place.dimension.center",
    "pcb.place.coordinate",
    "pcb.place.drill_table",
    "pcb.place.layer_stack_table",
    "edit.align.align_to_grid",
    "edit.align.move_all_components_origin_to_grid",
    "edit.align.position_component_text",
    "pcb.designators.tidy",
    "edit.align.align",
    "edit.move.break_track",
    "edit.move.drag_track_end",
    "edit.slice_tracks",
    "edit.move.component",
    "edit.move.flip_selection",
    "edit.snap_selection_to_grid",
    "edit.select.lasso_select",
    "edit.select.all_on_layer",
    "edit.deselect.all_on_layer",
    "edit.select.free_objects",
    "edit.deselect.free_objects",
    "edit.select.all_locked",
    "edit.deselect.all_locked",
    "edit.select.physical_connection",
    "edit.select.component_connections",
    "edit.select.component_nets",
    "pcb.design.board_shape.define_from_selected_objects",
    "pcb.design.board_shape.from_selected",
    "pcb.design.board_shape.create_primitives_from_board_shape",
    "pcb.route.glossing.gloss_selected",
    "pcb.route.glossing.gloss_net",
    "pcb.route.glossing.gloss_all",
    "pcb.route.retrace_selected",
    "pcb.route.remove_loops",
    "pcb.tools.update_footprint_from_library",
    "pcb.tools.update_from_pcb_libraries",
    "pcb.tools.reannotate.re_annotate",
    "pcb.route.fanout.fan_out_selected_components",
    "pcb.route.fanout.fan_out_component",
    "pcb.route.fanout.component",
    "pcb.design.netlist.create_netlist_from_connected_copper",
    "pcb.design.netlist.edit_nets",
    "pcb.design.netlist.netlist_manager",
    "edit.move.re_route",
    "pcb.route.re_route",
    "pcb.tools.component_placement.reposition_selected_components",
    "pcb.route.fanout.fan_out_net",
    "pcb.route.fanout.fan_out_pad",
    "pcb.route.fanout.fan_out_connection",
    "pcb.route.slice_tracks",
    "pcb.tools.select_net_by_layer",
    "pcb.tools.net_length_report",
    "pcb.tools.equalize_net_lengths",
    "pcb.tools.place_hidden_origin",
    "pcb.tools.outline_selected_objects",
    "pcb.tools.remove_unused_pad_shapes",
    "pcb.tools.convert_via_style",
    "pcb.tools.legacy_tools.convert_to_standard_via",
    "pcb.tools.convert.convert_selected_lines_to_tracks",
    "pcb.tools.convert.convert_selected_tracks_to_lines",
    "pcb.tools.convert.convert_selected_arcs_to_tracks",
    "pcb.tools.convert.explode_component_to_free_primitives",
    "pcb.tools.convert.create_union_from_selected_objects",
    "pcb.tools.convert.break_union",
    "pcb.tools.component_placement.align_components",
    "pcb.tools.via_stitching_shielding.add_stitching_to_net",
    "pcb.tools.via_stitching_shielding.add_shielding",
    "pcb.tools.via_stitching_shielding.remove_stitching_vias",
    "edit.duplicate",
    "edit.rubber_stamp",
    "edit.mirror_x",
    "edit.part_actions.next_part",
    "edit.part_actions.previous_part",
    "edit.mirror_y",
    "edit.select.connected_copper",
    "edit.deselect.all",
    "sch.tools.annotation.reset_schematic_designators",
    "sch.tools.annotation.back_annotate_schematics",
    "sch.tools.annotation.import_component_designators",
    "sch.place.parameter",
    "edit.parameter_manager",
    "sch.tools.parameter_manager",
    "sch.tools.annotation.reset_duplicate_schematic_designators",
    "pcb.tools.reset_error_markers",
    "edit.align.align_left",
    "edit.align.align_right",
    "edit.align.align_top",
    "edit.align.align_bottom",
    "edit.align.align_horizontal_centers",
    "edit.align.align_vertical_centers",
    "edit.align.distribute_horizontally",
    "edit.align.distribute_vertically",
    "edit.align.increase_horizontal_spacing",
    "edit.align.decrease_horizontal_spacing",
    "edit.align.increase_vertical_spacing",
    "edit.align.decrease_vertical_spacing",
    "sch.design.create_sheet_from_symbol",
    "sch.design.create_symbol_from_sheet",
    "pcb.tools.component_placement.arrange_within_rectangle",
    "pcb.tools.component_placement.arrange_within_room",
    "pcb.tools.component_placement.lock",
    "pcb.tools.component_placement.unlock",
    "view.panel.components",
    "view.panel.manufacturer_part_search",
    "view.panel.navigator",
    "view.panel.pcb",
    "view.panel.pcb_list",
    "view.panel.sch_list",
    "view.panel.view_configuration",
    "view.view_configuration",
    "view.panel.pcb_filter",
    "pcb.layer_stack",
    "pcb.design.classes",
    "view.panel.pcb_rules_and_violations",
    "view.panel.explorer",
    "view.panel.storage_manager",
    "project.version_control.commit",
    "project.version_control.show_history",
    "project.version_control.push",
    "project.version_control.pull",
    "project.version_control.set_remote",
    "project.version_control.release",
    "project.release_project",
    "view.panel.differences",
    "reports.board_information",
    "reports.measure_selected_objects",
    "reports.net_status_list",
    "reports.routing_status",
    "reports.net_connectivity",
    "reports.report_single_pin_nets",
    "reports.report_duplicate_net_names",
    "reports.report_project_statistics",
    "edit.jump.jump_to_origin",
    "edit.jump.jump_to_location",
    "edit.jump.jump_to_net",
    "edit.jump.jump_to_previous_position",
    "edit.jump.jump_to_next_position",
    "reports.bill_of_materials",
    "reports.simple_bom",
    "reports.component_cross_reference",
    "reports.report_project_hierarchy",
    "reports.measure_distance",
    "pcb.reports.measure_distance",
    "reports.project_variants",
    "project.variants",
    "pcb.design.variants",
    "sch.design.template.general_template",
    "sch.design.template.set_template_file_name",
    "sch.design.template.update_template",
    "sch.design.template.remove_current_template",
    "sch.design.template.remove_template",
    "edit.find_similar",
    "edit.clear_filter",
    "view.panel.sch_filter",
    "sch.tools.compile_mask",
    "sch.tools.properties",
    "help.shortcut_keys",
    "help.keyboard_shortcuts",
    "help.check_for_updates",
    "edit.change",
    "edit.copy_as_text",
    "edit.select.selected_net_labels",
    "edit.deselect.all_on_current_document",
    "edit.deselect.all_open_documents",
    "edit.move.bring_to_front_of",
    "edit.move.send_to_back_of",
    "edit.find",
    "edit.replace_text",
    "edit.find_next",
    "pcb.view.single_layer_mode",
    "project.show_differences",
    "project.output_jobs",
    "project.component_links",
    "edit.undo_history",
    "help.getting_started",
    "help.altium_help",
    "help.release_notes",
    "help.set_up",
    "app.close",
    "app.close_project",
    "app.recent_projects.clear_recent_projects",
    "pcb.place.component",
    "pcb.place.interactive_routing",
    "pcb.drc.run",
    "design.check",
    "sch.tools.erc",
    "project.compile_pcb_project",
    "pcb.rules",
    "reports.design_rule_check",
    "app.fabrication_outputs.gerber_files",
    "app.fabrication_outputs.gerber_x2_files",
    "app.fabrication_outputs.gerber_setup",
    "app.fabrication_outputs.nc_drill_setup",
    "app.fabrication_outputs.nc_drill_files",
    "app.fabrication_outputs.test_point_report",
    "app.fabrication_outputs.ipc_2581_files",
    "app.assembly_outputs.generate_pick_and_place_files",
    "app.assembly_outputs.assembly_drawings",
    "app.export.nc_drill_files",
    "app.export.netlist",
    "app.export.ipc_2581_files",
    "app.export.step_3d",
    "pcb.design.board_shape.define_from_rectangle",
    "pcb.design.board_shape.redefine_board_shape",
    "pcb.place.polygon_pour",
    "pcb.place.fill",
    "pcb.place.embedded_board_array_panelize",
    "pcb.design.panelization",
    "app.new.panel",
    "pcb.place.solid_region",
    "pcb.place.solid_region_board_cutout",
    "pcb.place.polygon_pour_cutout",
    "pcb.place.keepout.region",
    "pcb.place.keepout.fill",
    "pcb.place.keepout.track",
    "pcb.tools.polygon_pours.polygon_manager",
    "pcb.place.string",
    "pcb.place.hole",
    "pcb.tools.repour_all",
    "pcb.tools.polygon_pours.repour_selected",
    "pcb.route.diff_pair",
    "pcb.route.auto_route.pair",
    "pcb.route.differential_pair",
    "pcb.place.interactive_differential_pair_routing",
    "pcb.tools.interactive_differential_pair_routing",
    "pcb.route.tune_length",
    "pcb.route.length_tuning",
    "pcb.tools.interactive_length_tuning",
    "pcb.route.diff_pair_length_tuning",
    "pcb.route.interactive_diff_pair_length_tuning",
    "pcb.tools.interactive_diff_pair_length_tuning",
    "pcb.route.interactive_skew_tuning",
    "pcb.tools.interactive_skew_tuning",
    "edit.cycle_corner_mode",
    "view.grids.toggle_electrical_grid",
    "pcb.route.cycle_conflict_mode",
    "pcb.route.replace_old",
    "pcb.route.choose_width",
    "pcb.route.choose_via_size",
    "pcb.route.arc_smaller",
    "pcb.route.arc_larger",
    "pcb.layer.flip",
    "view.switch_layer.top_layer",
    "view.switch_layer.bottom_layer",
    "view.switch_layer.next_layer",
    "view.switch_layer.previous_layer",
    "view.switch_layer.previous_signal_layer",
    "edit.properties",
    // Board editing (shell/board_edit.rs).
    "edit.select.all",
    "edit.select.net",
    "edit.move.move_selection_by_x_y",
    "edit.origin.set",
    "edit.origin.reset",
    "edit.jump.jump_to_component",
    "pcb.route.unroute.all",
    "pcb.route.unroute.net",
    "pcb.route.unroute.connection",
    "pcb.route.unroute.component",
    "pcb.place.pad",
    "pcb.place.arc",
    "pcb.place.arc.arc_edge",
    "pcb.place.arc.arc_any_angle",
    "pcb.place.arc.full_circle",
    "pcb.place.slot",
    "pcb.place.keepout.arc",
    "pcb.place.keepout.full_circle",
    "pcb.place.text_frame",
    "pcb.place.room",
    "pcb.tools.convert.create_region_from_selected_primitives",
    "pcb.tools.convert.create_board_cutout_from_selected_primitives",
    "pcb.tools.convert.create_polygon_from_selected_primitives",
    "pcb.tools.polygon_pours.repour_modified",
    "pcb.tools.polygon_pours.shelve_selected",
    "pcb.tools.polygon_pours.restore_selected",
    "pcb.tools.polygon_pours.shelve_all_polygons",
    "pcb.tools.polygon_pours.restore_all_polygons",
    "pcb.design.board_options",
    "pcb.design.move_origin",
    "pcb.design.board_shape.edit_board_shape",
    "pcb.design.differential_pair.differential_pairs_editor",
    "pcb.design.differential_pair.add_differential_pair",
    "view.show_variants",
    "edit.make_excluded_from_variants",
    // View, Project and File items in shell/viewcmds.rs.
    "view.50",
    "view.100",
    "view.200",
    "view.400",
    "view.area",
    "view.around_point",
    "view.selected_objects",
    "view.pan",
    "view.refresh",
    "view.full_screen",
    "view.status_bar",
    "view.grid_menu",
    "view.grids.cycle_snap_grid",
    "view.grids.toggle_visible_grid",
    "view.grids.toggle_snap_grid",
    "view.snap.options",
    "view.snap.toggle_axes",
    "view.grids.set_snap_grid",
    "view.grids.set_global_snap_grid",
    "view.grids.grid_manager",
    "view.highlight_nets",
    "view.clear_highlights",
    "view.show_pad_numbers",
    "view.show_net_names",
    "view.show_origin_marker",
    "view.connections.show_all",
    "view.connections.hide_all",
    "view.connections.show_net",
    "view.connections.hide_net",
    "view.connections.show_component_nets",
    "view.connections.hide_component_nets",
    "project.compile_document",
    "project.add_new_to_project.schematic",
    "project.add_new_to_project.pcb",
    "project.add_new_to_project.schematic_library",
    "app.new.library.schematic_library",
    // The footprint side of the part editor (shell/libdoc.rs).
    "app.new.library.pcb_library",
    "sch.design.add_remove_library",
    "project.add_new_to_project.pcb_library",
    "edit.set_reference.pin1",
    "edit.set_reference.center",
    "edit.set_reference.location",
    "pcb.place.pad_array",
    "pcb.edit_footprint",
    "part.wizard",
    "part.tool.pin",
    "part.tool.line",
    "part.tool.rect",
    "part.tool.arc",
    "part.tool.text",
    "schlib.tools.remove_component",
    "schlib.tools.copy_component",
    "schlib.tools.component_properties",
    "schlib.tools.rename_component",
    "schlib.tools.next_component",
    "schlib.tools.previous_component",
    "schlib.tools.first_component",
    "schlib.tools.last_component",
    "schlib.tools.update_schematics",
    "schlib.tools.update_from_library",
    "schlib.place.rounded_rectangle",
    "schlib.place.polygon",
    "schlib.place.ellipse",
    "schlib.place.bezier",
    "part.unit.add",
    "part.unit.remove",
    "project.add_existing_to_project",
    "project.remove_from_project",
    "project.delete_file",
    "project.project_options",
    "sch.tools.net_identifier_scope",
    "project.version_control.diff",
    "project.version_control.revert",
    "app.save_copy_as",
    "app.close_all_documents",
    "app.recent_documents.clear_recent_documents",
    "app.import.altium",
    "app.import.kicad_project",
    "app.export.kicad",
];

/// Built for a sheet only: a board's menu has these too, still as Soon.
const SHEET_ONLY: &[&str] = &["edit.smart_paste"];

pub fn is_built(command: &str) -> bool {
    BUILT.contains(&command)
}

/// Whether what is not built yet is shown, marked Soon. A development or beta build shows it; a
/// release (or a candidate for one) leaves it out. `COPPERCRAFT_RELEASE_VIEW=1` gives a development
/// build the release's view. It goes by the build, not by the update channel picked in Preferences.
pub fn shown() -> bool {
    #[cfg(test)]
    if release_view::on() {
        return false;
    }
    static SHOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SHOWN.get_or_init(|| shown_in(Channel::built(), std::env::var("COPPERCRAFT_RELEASE_VIEW").is_ok_and(|v| v == "1")))
}

fn shown_in(built: Option<Channel>, release_view: bool) -> bool {
    match built {
        Some(Channel::Main) => false,
        Some(Channel::Staging) => true,
        None => !release_view,
    }
}

/// The release's view for one test: [`shown`] says no on this thread until the guard goes.
#[cfg(test)]
pub mod release_view {
    thread_local!(static ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

    pub struct Guard;

    impl Drop for Guard {
        fn drop(&mut self) {
            ON.set(false);
        }
    }

    #[must_use]
    pub fn set() -> Guard {
        ON.set(true);
        Guard
    }

    pub fn on() -> bool {
        ON.get()
    }
}

/// Whether a menu row for `command` works in the editor `context` stands for.
pub fn works(command: &str, context: Context) -> bool {
    is_built_in(command, context) || super::file_menu::is_recent_entry(command)
}

/// Whether `command` is built in the editor `context` stands for.
pub fn is_built_in(command: &str, context: Context) -> bool {
    is_built(command) && !(context == Context::Pcb && SHEET_ONLY.contains(&command))
}

/// A small "Soon" pill ending at `right`, vertically centred on `cy`; returns its width.
pub fn pill(ui: &Ui, right: f32, cy: f32) -> f32 {
    let t = Tokens::get();
    let font = FontId::proportional((t.font_small - 1.0).max(9.0));
    let galley = ui.painter().layout_no_wrap("Soon".into(), font, t.accent);
    let size = galley.size() + vec2(10.0, 2.0);
    let r = Rect::from_min_size(egui::pos2(right - size.x, cy - size.y / 2.0), size);
    ui.painter().rect_filled(r, size.y / 2.0, t.accent_soft);
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, t.accent);
    size.x
}

/// One menu row: optional icon, label, shortcut, and a Soon pill when the command is not built.
/// The width a [`menu_row`] needs, so a menu can size every row to its widest.
pub fn row_width(ui: &Ui, label: &str, shortcut: Option<&str>, built: bool) -> f32 {
    let font = FontId::proportional(Tokens::get().font_label);
    let w = |s: &str| ui.painter().layout_no_wrap(s.into(), font.clone(), Color32::WHITE).size().x;
    28.0 + w(label) + 24.0 + shortcut.map_or(0.0, |s| w(s) + 16.0) + if built { 0.0 } else { 44.0 } + 8.0
}

pub fn menu_row(ui: &mut Ui, width: f32, icon: Option<&str>, label: &str, accel: Option<usize>, shortcut: Option<&str>, built: bool) -> Response {
    let t = Tokens::get();
    let font = FontId::proportional(t.font_label);
    let (r, resp) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.painter().rect_filled(r.shrink2(vec2(2.0, 0.0)), t.radius_sm, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let ink = if built { t.form_ink } else { t.form_dim };
    if let Some(name) = icon {
        super::icons::paint(ui.painter(), Rect::from_center_size(egui::pos2(r.left() + 15.0, r.center().y), vec2(14.0, 14.0)), name, ink);
    }
    let galley = ui.painter().layout_job(super::accel::job(label, accel, font.clone(), ink));
    ui.painter().galley(egui::pos2(r.left() + 28.0, r.center().y - galley.size().y / 2.0), galley, ink);
    let mut right = r.right() - 8.0;
    if !built {
        right -= pill(ui, right, r.center().y) + 8.0;
    }
    if let Some(keys) = shortcut {
        ui.painter().text(egui::pos2(right, r.center().y), Align2::RIGHT_CENTER, keys, font, t.form_dim);
    }
    if !built { resp.on_hover_text("Coming soon") } else { resp }
}

/// A section heading for a group of soon fields.
pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new(title).strong().color(Tokens::get().form_dim));
}

/// A field that is not built yet: its label greyed, a Soon pill at the right, and no editor.
/// The row stays inside the visible part of the panel (its clip rect, left of a floating scroll
/// bar) and a label too long for it ends in an ellipsis, so the pill is never cut off. A release draws nothing.
pub fn field_row(ui: &mut Ui, label: &str) {
    if !shown() {
        return;
    }
    let t = Tokens::get();
    let right = ui.available_rect_before_wrap().right().min(ui.clip_rect().right() - 8.0);
    let (r, resp) = ui.allocate_exact_size(vec2((right - ui.cursor().left()).max(80.0), 20.0), Sense::hover());
    let pill_w = pill(ui, r.right() - 4.0, r.center().y);
    let mut job = egui::text::LayoutJob::simple_singleline(label.into(), FontId::proportional(t.font_label), t.form_dim);
    job.wrap = egui::text::TextWrapping::truncate_at_width((r.width() - pill_w - 16.0).max(10.0));
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(egui::pos2(r.left() + 4.0, r.center().y - galley.size().y / 2.0), galley, t.form_dim);
    resp.on_hover_text(format!("{label}: coming soon"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_release_leaves_out_what_is_not_built() {
        assert!(!shown_in(Some(Channel::Main), false), "a release or a candidate");
        assert!(shown_in(Some(Channel::Staging), false) && shown_in(Some(Channel::Staging), true), "a beta, whatever is asked");
        assert!(shown_in(None, false) && !shown_in(None, true), "a development build does as asked");
    }
}
