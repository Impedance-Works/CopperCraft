//! Every kind of violation the electrical check reports, with its name, group and default level.
//!
//! Names and groups: Altium Designer's "Design Validation" and CircuitStudio's "Violations
//! Associated with ..." pages. Default levels: the CircuitStudio pages and the `TypeN=` lines that
//! project files nobody has changed hold in `[Electrical Rules Check]`.
//!
//! One differs on purpose: Altium reports Duplicate Sheet Symbol Names as an Error, but two sheet
//! symbols of one name are how CopperCraft draws a sheet used twice, so they get a Warning.

use crate::erc_options::Level::{self, Error, Fatal, NoReport, Warning};

/// One kind of violation.
#[derive(Debug, Clone, Copy)]
pub struct Check {
    pub id: &'static str,
    /// Altium's name for it, or ours when Altium has no such check.
    pub name: &'static str,
    /// The same in plain words.
    pub plain: &'static str,
    /// The heading Project Options > Error Reporting lists it under.
    pub group: &'static str,
    /// The level it has unless one is set for it. `None`: the connection matrix says. A kind at
    /// No Report is not looked for.
    pub level: Option<Level>,
    /// N of its `TypeN=` line in a .PrjPcb; 0 when Altium has none.
    pub altium: u16,
    /// Whether it is found at a spot a No ERC marker can be put on.
    pub waivable: bool,
}

const fn check(group: &'static str, id: &'static str, name: &'static str, plain: &'static str, level: Option<Level>, altium: u16, waivable: bool) -> Check {
    Check { id, name, plain, group, level, altium, waivable }
}

pub const KINDS: &[Check] = &[
    check("Nets", "unconnected_pin", "Unconnected pin", "A pin wired to nothing", None, 0, true),
    check("Nets", "single_pin_net", "Nets with only one pin", "A net that reaches a single pin", Some(NoReport), 59, true),
    check("Nets", "undriven_input", "Nets containing floating input pins", "Input pins joined only to each other", Some(Error), 11, true),
    check("Nets", "no_driving_source", "Nets with no driving source", "An input that reaches only passive parts", Some(Warning), 10, true),
    check("Nets", "no_load", "Signals with no load", "An output whose net has nothing to receive it", Some(Warning), 60, true),
    check("Nets", "power_without_source", "Power pins with no source", "Power pins no supply or power port feeds", Some(Error), 0, true),
    check("Nets", "output_conflict", "Conflicting outputs", "Outputs driving each other", None, 0, true),
    check("Nets", "pin_conflict", "Conflicting pin types", "Pin types that should not share a net", None, 0, true),
    check("Nets", "connection_problem", "Nets with possible connection problems", "A port or sheet entry against what shares its net", None, 12, true),
    check("Nets", "similar_objects", "Nets containing multiple similar objects", "Ports or sheet entries of one type on one net", None, 13, true),
    check("Nets", "power_scope", "Global Power-Object scope changes", "A power port on the net of a port, where Altium stops it reaching other sheets", Some(Warning), 0, true),
    check("Nets", "unconnected_object", "Unconnected objects in net", "A port or sheet entry wired to nothing", None, 0, true),
    check("Nets", "net_short", "Nets with multiple names", "One net with two names", Some(Warning), 14, true),
    check("Nets", "net_name_spelling", "Net names that differ only in capital letters", "One net with its name spelled two ways", Some(Warning), 0, true),
    check("Nets", "duplicate_nets", "Duplicate Nets", "Two separate nets with one name", Some(Error), 34, true),
    check("Nets", "pin_on_two_nets", "Pin on two nets", "One pin wired differently on two units of a part", Some(Error), 0, true),
    check("Nets", "hidden_net_added", "Adding hidden net to sheet", "Hidden pins that make a net nothing drawn is on", Some(Warning), 15, true),
    check("Nets", "hidden_pin_joined", "Adding Items from hidden net to net", "Hidden pins joined to a drawn net by name", Some(Warning), 16, true),
    check("Nets", "netlist", "Other net naming problems", "Other net naming problems", Some(Warning), 0, false),
    check("Nets", "wire_through_pin", "Wire across a part", "A wire running across both ends of a part", Some(Warning), 0, true),
    check("Nets", "corner_on_wire", "Wire corner on another wire", "A wire corner on the side of another wire, which do not join", Some(Warning), 0, true),
    check("Nets", "wire_over_pin", "Wire over a pin", "A wire running over a pin without ending on it, and no junction or power port on the pin", Some(Warning), 0, true),
    check("Nets", "unconnected_wire", "Unconnected wires", "A wire end on nothing", Some(Warning), 8, true),
    check("Nets", "floating_net_label", "Floating net labels", "A net label on nothing", Some(Warning), 57, true),
    check("Nets", "floating_power_object", "Floating power objects", "A power port on nothing", Some(Warning), 58, true),
    check("Nets", "net_parameter_no_name", "Net Parameters with no name", "A net parameter with no name", Some(Warning), 18, true),
    check("Nets", "net_parameter_no_value", "Net Parameters with no value", "A net parameter with no value", Some(Warning), 19, true),
    check("Nets", "duplicate_ports", "Sheets containing duplicate ports", "A port repeated on a sheet", Some(Warning), 37, true),
    check("Nets", "port_no_match", "Port with no matching ports", "A port name used once", Some(Warning), 154, true),
    check("Nets", "diff_pair_missing_positive", "Missing Positive Net in Differential Pair", "A differential pair with no positive net", Some(Error), 70, true),
    check("Nets", "diff_pair_missing_negative", "Missing Negative Net in Differential Pair", "A differential pair with no negative net", Some(Error), 71, true),
    check("Nets", "diff_pair_multiple", "Same Net used in Multiple Differential Pairs", "A net in two differential pairs", Some(Error), 72, true),
    check("Nets", "diff_pair_polarity_inverted", "Differential Pair Net Connection Polarity Inversed", "A differential pair wired the wrong way round", Some(Warning), 74, true),
    check("Nets", "diff_pair_unconnected_pin", "Differential Pair Net Unconnected To Differential Pair Pin", "One side of a pair misses its pin on a part the other side reaches", Some(Error), 75, true),
    check("Nets", "diff_pair_wrong_pin", "Differential Pair Unproperly Connected to Device", "One side of a pair is on another pin of the part than the pair's own", Some(Error), 0, true),
    check("Buses", "bus_type_mismatch", "Mismatched electrical types on bus", "A bus is an input at its sheet entry and an output at its port, or the like", Some(Warning), 23, true),
    check("Buses", "bus_index_out_of_range", "Bus indices out of range", "A bus index outside the bus range", Some(Warning), 24, true),
    check("Buses", "bus_range_syntax", "Bus range syntax errors", "A bus range written wrongly", Some(Error), 25, true),
    check("Buses", "bus_illegal_range", "Illegal bus range values", "A bus range with a negative index", Some(Error), 27, true),
    check("Buses", "bus_width_mismatch", "Mismatched bus widths", "Bus widths differ between a sheet entry and its port", Some(Warning), 28, true),
    check("Buses", "bus_short", "Nets of one bus shorted together", "Two nets of a bus joined at a port or sheet entry", Some(Error), 0, true),
    check("Buses", "bus_ordering", "Mismatched bus label ordering", "Bus ranges running opposite ways", Some(Warning), 29, true),
    check("Buses", "bus_mixed_labels", "Mixed generic and numeric bus labeling", "A bus range with letters beside one with numbers", Some(Warning), 30, true),
    check("Buses", "bus_wire_mismatch", "Mismatched Bus/Wire object on Wire/Bus", "A wire ending on a bus, or a bus name on a wire", Some(Error), 56, true),
    check("Components", "unannotated", "Un-Designated parts requiring annotation", "A part not numbered", Some(Warning), 31, true),
    check("Components", "duplicate_designator", "Duplicate Part Designators", "Two parts with the same designator", Some(Error), 32, false),
    check("Components", "duplicate_sub_parts", "Components containing duplicate sub-parts", "One unit of a part placed twice", Some(Error), 38, false),
    check("Components", "missing_unit", "Unused sub-part in component", "A unit of a multi-part component not placed", Some(Warning), 53, true),
    check("Components", "no_footprint", "Missing Component Models", "A part with no footprint", Some(Warning), 43, true),
    check("Components", "invalid_pin_mapping", "Component Implementations with invalid pin mappings", "A pin with no pad on the footprint", Some(Error), 50, true),
    check("Components", "component_duplicate_pins", "Components with duplicate pins", "A symbol with a pin number twice", Some(Warning), 35, true),
    check("Components", "extra_mode_pin", "Extra pin found in component display mode", "Another drawing of the part has a pin its normal one lacks", Some(Warning), 54, true),
    check("Components", "missing_mode_pin", "Missing pin found in component display mode", "Another drawing of the part lacks a pin its normal one has", Some(Warning), 55, true),
    check("Components", "pin_visibility_mismatch", "Mismatched pin visibility", "A pin hidden on one unit only", Some(Error), 40, true),
    check("Components", "hidden_pin_mismatch", "Mismatched hidden pin connections", "A hidden pin on different nets on two units", Some(Error), 39, true),
    check("Components", "sheet_symbol_duplicate_entry", "Sheet Symbol with duplicate entries", "A sheet entry repeated", Some(Error), 36, true),
    check("Components", "duplicate_sheet_index", "Sheet Symbols with duplicated indexes", "Two repeated sheet symbols that make the same channel", Some(Error), 0, true),
    check("Documents", "missing_child_sheet", "Missing child sheet for sheet symbol", "A sheet symbol with no sheet", Some(Error), 3, true),
    check("Documents", "ambiguous_sheet_path", "Ambiguous Device Sheet Path Resolution", "A sheet symbol file that fits several sheets", Some(Warning), 99, true),
    check("Documents", "sheet_name_clash", "Duplicate Sheet Symbol Names", "Two sheet symbols with one name", Some(Warning), 33, true),
    check("Documents", "port_not_linked", "Port not linked to parent sheet symbol", "A port with no sheet entry above", Some(Error), 5, true),
    check("Documents", "sheet_entry_no_port", "Sheet Entry not linked to child sheet", "A sheet entry with no matching port", Some(Error), 6, true),
    check("Documents", "multiple_top_level", "Multiple Top-Level Documents", "More than one top sheet", Some(Error), 65, false),
    check("Documents", "duplicate_project_files", "Sheet Names Clash", "Two sheets stored as one file", Some(Error), 100, false),
    check("Documents", "circular_sheets", "Circular Document Dependency", "A sheet that contains itself", Some(Fatal), 119, true),
    check("Documents", "repeated_sheet", "Repeated sheet set up wrongly", "A repeated sheet set up wrongly", Some(Error), 0, true),
    check("Harnesses", "harness_conflicting_definition", "Conflicting Harness Definition", "A harness type defined twice", Some(Fatal), 83, false),
    check("Harnesses", "harness_missing_type", "Missing Harness Type on Harness", "A harness connector with no type, or a harness that reaches no connector", Some(Fatal), 84, true),
    check("Harnesses", "harness_unknown_type", "Unknown Harness Type", "A harness connector of an unknown type", Some(Fatal), 85, true),
    check("Harnesses", "harness_type_syntax", "Harness Connector Type Syntax Error", "A harness type name with characters it cannot have", Some(Warning), 89, true),
    check("Harnesses", "harness_type_mismatch", "Multiple Harness Types on Harness", "Mixed harness types", Some(Warning), 90, true),
    check("Harnesses", "bus_on_harness", "Bus Object on a Harness", "A bus, or a bus name, on a signal harness", Some(Error), 86, true),
    check("Harnesses", "harness_on_wire", "Harness Object on a Wire", "A wire on a signal harness, or on a port or sheet entry that carries one", Some(Error), 87, true),
    check("Harnesses", "harness_on_bus", "Harness Object on a Bus", "A signal harness on a bus, or a bus on a port or sheet entry that carries one", Some(Error), 88, true),
    check("Harnesses", "harness_unconnected_entry", "Unconnected Harness Entry", "A harness entry connected to nothing", Some(Warning), 152, true),
    check("Harnesses", "harness_invalid_connection", "Invalid Connection to a Harness Connector", "A wire, bus or signal harness ending on a harness connector away from its entries", Some(Warning), 153, true),
    check("Harnesses", "harness_entry_unmatched", "Harness entry with no partner", "A harness entry the other connector lacks", Some(Warning), 0, true),
    check("Harnesses", "harness_dangling", "Harness connector left unconnected", "A harness connector left unconnected", Some(Warning), 0, true),
    check("Parameters", "parameter_type_conflict", "Same parameter containing different types", "A net parameter with two types", Some(Error), 42, true),
    check("Parameters", "parameter_value_conflict", "Same parameter containing different values", "A net parameter with two values", Some(NoReport), 41, true),
    check("Others", "floating_directive", "Floating Directive Object", "A directive or a blanket on no net", Some(Warning), 125, true),
    check("Others", "outside_sheet", "Object not completely within sheet boundaries", "An object outside the sheet border", Some(Warning), 2, true),
    check("Others", "off_grid", "Off-grid object", "An object between the points of any usual grid", Some(Warning), 1, true),
    check("Others", "under_title_block", "Object under the title block", "An object under the title block", Some(Warning), 0, true),
    check("Drawing", "overlapping_text", "Text overlapping something", "Text overlapping something", Some(NoReport), 0, true),
    check("Drawing", "overlapping_objects", "Objects overlapping", "Objects overlapping", Some(NoReport), 0, true),
];

/// The kind called `id`.
pub fn kind(id: &str) -> Option<&'static Check> {
    KINDS.iter().find(|k| k.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_names_and_altium_numbers_are_unique() {
        for (i, a) in KINDS.iter().enumerate() {
            for b in &KINDS[..i] {
                assert!(a.id != b.id && a.name != b.name && (a.altium == 0 || a.altium != b.altium), "{} and {}", a.id, b.id);
            }
        }
    }
}
