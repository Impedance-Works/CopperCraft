//! Plain words for design.check results: one sentence on what is wrong and one on what to do.

use serde_json::Value;

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string).or_else(|| v.get("message").and_then(Value::as_str).map(str::to_string))
}

fn head(details: &[Value], max: usize) -> String {
    let all: Vec<String> = details.iter().filter_map(text).collect();
    let shown: Vec<&str> = all.iter().take(max).map(String::as_str).collect();
    let more = all.len().saturating_sub(max);
    if more > 0 { format!("{} and {more} more", shown.join("; ")) } else { shown.join("; ") }
}

/// The names at the start of each detail, cut at the first marker in `cut`, with a count of those left out.
fn names(details: &[Value], max: usize, cut: &[&str]) -> String {
    let all: Vec<String> = details.iter().filter_map(text).map(|s| cut.iter().find_map(|c| s.split_once(c).map(|(a, _)| a.to_string())).unwrap_or(s)).collect();
    let shown: Vec<&str> = all.iter().take(max).map(String::as_str).collect();
    let more = all.len().saturating_sub(max);
    if more > 0 { format!("{}, and {more} more", shown.join(", ")) } else { shown.join(", ") }
}

pub(super) fn describe(name: &str, details: &[Value], fix: &str) -> (String, String) {
    if details.is_empty() {
        return (String::new(), String::new());
    }
    let n = details.len();
    let h = |max: usize| head(details, max);
    let l = |max: usize, cut: &[&str]| names(details, max, cut);
    let (what, advice) = match name {
        "sheets_opened" => (format!("{} missing when the project opened, so their parts and wires are not checked: {}", if n == 1 { "1 sheet was".to_string() } else { format!("{n} sheets were") }, h(3)), "Put each missing sheet file back beside the project, or remove its line from the project file, then open the project again.".to_string()),
        "outline" => ("The board has no outline, so its shape is not known".to_string(), "Draw the board outline first (Design > Board Shape).".to_string()),
        "import_age" => (format!("{} imported from an older Altium project and may have been read wrongly: {}", if n == 1 { "1 board was".to_string() } else { format!("{n} boards were") }, h(3)), "Import the Altium project again and use the new project; make again any changes made here since.".to_string()),
        "erc" => (format!("{} in the schematic: {}", if n == 1 { "1 electrical rule error stops the board".to_string() } else { format!("{n} electrical rule errors stop the board") }, h(3)), "Open the schematic and fix each electrical rule violation, then check again.".to_string()),
        "drc" => (format!("{}: {}", if n == 1 { "1 design rule violation stops the board".to_string() } else { format!("{n} design rule violations stop the board") }, h(3)), "Fix the parts or tracks each violation names, then check again.".to_string()),
        "unrouted" => (format!("{}: {}", if n == 1 { "1 connection is not routed".to_string() } else { format!("{n} connections are not routed") }, h(3)), "Route each listed connection, or cover it with a pour on its net.".to_string()),
        "pours_current" => (format!("{}: {}", if n == 1 { "1 polygon pour is out of date".to_string() } else { format!("{n} polygon pours are out of date") }, h(3)), "Repour the polygons on the board each message names, then check again.".to_string()),
        "variants" => (format!("{}: {}", if n == 1 { "1 variant entry is wrong".to_string() } else { format!("{n} variant entries are wrong") }, h(3)), "Fix each listed variant entry in Variant Management or the BOM.".to_string()),
        "dormant_variant_entries" => (format!("{}: {}", if n == 1 { "1 variant entry applies to no part".to_string() } else { format!("{n} variant entries apply to no part") }, h(3)), "Remove the old entries from the variant.".to_string()),
        "mpn" => (
            format!("{}: {}", if n == 1 { "1 part has no MPN, so the assembler can't buy it".to_string() } else { format!("{n} parts have no MPN, so the assembler can't buy them") }, l(10, &[])),
            if fix.contains("variant") {
                "Open the BOM and fill in the MPN column (in Variant Management for a variant), or set the part to Do Not Fit.".to_string()
            } else {
                "Open the BOM and fill in the MPN column, or set the part to Do Not Fit.".to_string()
            },
        ),
        "lcsc" => (format!("{}: {}", if n == 1 { "1 part has no LCSC number, so JLCPCB may guess or skip it".to_string() } else { format!("{n} parts have no LCSC number, so JLCPCB may guess or skip them") }, l(10, &[":"])), "Open the BOM and fill in the LCSC column, or set the part to Do Not Fit.".to_string()),
        "value" => (format!("{}: {}", if n == 1 { "1 part has no value, so the assembler cannot check it".to_string() } else { format!("{n} parts have no value, so the assembler cannot check them") }, l(10, &[":"])), "Open the BOM and fill in the Comment or Value column, or set the part to Do Not Fit.".to_string()),
        "value_part_number" => (format!("{}: {}", if n == 1 { "1 part has a value that does not match its part number".to_string() } else { format!("{n} parts have a value that does not match their part number") }, h(3)), "Change the value or the part number so they agree, on the schematic or in the BOM for a variant.".to_string()),
        "alternate_footprint" => (format!("{}: {}", if n == 1 { "1 alternate part has a different footprint than the board".to_string() } else { format!("{n} alternate parts have a different footprint than the board") }, h(3)), "Choose an alternate with the same footprint, or check that this one fits and confirm its footprint.".to_string()),
        "only_on_board" => (format!("{}: {}", if n == 1 { "1 part uses a field only the board has".to_string() } else { format!("{n} parts use a field only the board has") }, h(3)), "Set the field on the schematic part and update the board, or clear it.".to_string()),
        "annotated" => (format!("{}: {}", if n == 1 { "1 part has no number yet".to_string() } else { format!("{n} parts have no number yet") }, l(10, &[])), "Number the parts on the schematic, then update the board.".to_string()),
        "unique_designators" => (format!("{}: {}", if n == 1 { "1 designator is used by more than one part".to_string() } else { format!("{n} designators are used by more than one part") }, l(10, &[" is used"])), "Delete the extra part, or give it its own designator on the schematic and update the board.".to_string()),
        "board_matches_schematic" => (format!("{}: {}", if n == 1 { "1 part does not match the schematic".to_string() } else { format!("{n} parts do not match the schematic") }, h(3)), if fix.contains("pcb.update_from_schematic") { "Update the board from the schematic, then check again.".to_string() } else { "Put the missing sheet back and open the project again, then update the board.".to_string() }),
        "net_names" => (format!("{}: {}", if n == 1 { "1 net has another name on the board".to_string() } else { format!("{n} nets have another name on the board") }, h(3)), "Update the board from the schematic so its nets have the schematic's names.".to_string()),
        "parts_on_board" => (format!("{}: {}", if n == 1 { "1 part has pads outside the board outline".to_string() } else { format!("{n} parts have pads outside the board outline") }, l(10, &[" has pads"])), "Move each listed part inside the board outline, or grow the outline.".to_string()),
        "courtyards_on_board" => (format!("{}: {}", if n == 1 { "1 part overhangs the board outline".to_string() } else { format!("{n} parts overhang the board outline") }, h(3)), "Move each listed part onto the board, or grow the outline; a connector meant to overhang the edge can stay.".to_string()),
        "copper_on_no_net" => (format!("{}: {}", if n == 1 { "1 piece of copper is on no net".to_string() } else { format!("{n} pieces of copper are on no net") }, h(3)), "Put each listed piece of copper on its net, or delete it; copper drawn for looks can stay.".to_string()),
        "keepouts" => (format!("{}: {}", if n == 1 { "1 piece of copper is in a keepout".to_string() } else { format!("{n} pieces of copper are in a keepout") }, h(3)), "Move the copper out of the keepout, or delete the keepout.".to_string()),
        "matched_lengths" => (format!("{}: {}", if n == 1 { "1 net is outside its length tolerance".to_string() } else { format!("{n} nets are outside their length tolerance") }, h(3)), "Lengthen each listed net to within the tolerance of the longest, or route a pair again so both sides run together.".to_string()),
        "unchecked_lengths" => (format!("{}: {}", if n == 1 { "1 length rule could not be checked".to_string() } else { format!("{n} length rules could not be checked") }, h(3)), "Rewrite each rule's scope or set the missing stackup value, then check again.".to_string()),
        "diff_pair_geometry" => (format!("{}: {}", if n == 1 { "1 differential pair does not match its rule".to_string() } else { format!("{n} differential pair problems do not match the rule") }, h(3)), "Route the pair again with the allowed width and gap and a via pair at each layer change, or change the rule.".to_string()),
        "acute_angles" => (format!("{}: {}", if n == 1 { "1 track corner is too sharp".to_string() } else { format!("{n} track corners are too sharp") }, h(3)), "Reroute each listed corner so its tracks meet at 90 degrees or more.".to_string()),
        "erc_warnings" => (format!("{} in the schematic: {}", if n == 1 { "1 electrical warning needs a look".to_string() } else { format!("{n} electrical warnings need a look") }, h(3)), "Open the schematic and fix each warning, then check again.".to_string()),
        "unverified_parts" => (format!("{}: {}", if n == 1 { "1 part has not been checked against its datasheet".to_string() } else { format!("{n} parts have not been checked against their datasheets") }, h(3)), "Check each part's pins and footprint against its datasheet, then mark it verified.".to_string()),
        "designators" => (format!("{}: {}", if n == 1 { "1 designator lies on another part or on pads".to_string() } else { format!("{n} designators lie on another part or on pads") }, h(3)), "Tidy the silkscreen to move each designator where it can be read, or move it by hand.".to_string()),
        "edge_connectors" => (format!("{}: {}", if n == 1 { "1 connector is too far in from the board edge".to_string() } else { format!("{n} connectors are too far in from the board edge") }, l(10, &[" ("])), "Move the connector so its board edge mark sits on the outline, and turn it so the socket faces out.".to_string()),
        "unverified_footprints" => (format!("{}: {}", if n == 1 { "1 footprint has not been checked against its datasheet".to_string() } else { format!("{n} footprints have not been checked against their datasheets") }, l(10, &[":"])), "Compare each land pattern with its manufacturer datasheet.".to_string()),
        "empty" => ("The board has no components".to_string(), "Add parts to the schematic and update the board.".to_string()),
        "fab" => (format!("{}: {}", if n == 1 { "1 item does not meet the fab's rules".to_string() } else { format!("{n} items do not meet the fab's rules") }, h(3)), "Fix each listed item, or import another fab's rules.".to_string()),
        "panel" => (format!("{}: {}", if n == 1 { "1 panel item does not fit".to_string() } else { format!("{n} panel items do not fit") }, h(3)), "Change the panel's rows, columns or rails, or move the listed copper in from the V-scores.".to_string()),
        _ => (format!("{}: {}", if n == 1 { "1 problem".to_string() } else { format!("{n} problems") }, h(3)), fix.to_string()),
    };
    (what, advice)
}

#[cfg(test)]
mod tests {
    use super::describe;
    use serde_json::json;

    #[test]
    fn every_check_has_a_sentence_on_what_is_wrong_and_what_to_do() {
        let names = [
            "sheets_opened", "outline", "import_age", "erc", "drc", "unrouted", "pours_current", "variants", "dormant_variant_entries", "mpn", "lcsc", "value",
            "value_part_number", "alternate_footprint", "only_on_board", "annotated", "unique_designators", "board_matches_schematic", "net_names", "parts_on_board",
            "courtyards_on_board", "copper_on_no_net", "keepouts", "matched_lengths", "unchecked_lengths", "diff_pair_geometry", "acute_angles", "erc_warnings",
            "unverified_parts", "designators", "edge_connectors", "unverified_footprints", "empty", "fab", "panel",
        ];
        for name in names {
            let (what, advice) = describe(name, &[json!("R1 has a problem"), json!("R2 has a problem")], "pcb.update_from_schematic {}");
            assert!(!what.is_empty() && !advice.is_empty(), "{name}: {what} / {advice}");
            assert!(what.contains("2 ") || what.starts_with("The board"), "{name}: {what}");
        }
    }

    #[test]
    fn missing_part_numbers_are_one_sentence_with_the_parts_named() {
        let details: Vec<_> = ["C1", "C10", "C2", "C3", "C4", "C5", "C6", "C7"].iter().map(|d| json!(d)).collect();
        let (what, advice) = describe("mpn", &details, "sch.set_param {}");
        assert!(what.starts_with("8 parts have no MPN, so the assembler can't buy them: C1, C10, C2, C3, C4, C5, C6, C7"), "{what}");
        assert!(advice.contains("Open the BOM") && advice.contains("MPN") && advice.contains("Do Not Fit"), "{advice}");
    }
}
