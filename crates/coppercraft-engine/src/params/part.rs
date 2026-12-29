//! Parameter lists; see the parent module.

#[allow(unused_imports)]
use super::{Kind, Param, p};

pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
        "part.footprint.use" => Some(const { &[
            p("part", Kind::Text, true, "Part id to link the footprint to."),
            p("from", Kind::Text, true, "Part id, footprint name, .kicad_mod file, or \"\" for no footprint."),
            p("library", Kind::Text, false, "Library that holds the named footprint; default search all libraries."),
        ] }),
        "part.search.supplier" => Some(const { &[
            p("query", Kind::Text, true, "Manufacturer part number or keywords to search for."),
            p("limit", Kind::Whole, false, "Most results to return, from 1 to 100; default 20."),
            p("refresh", Kind::Yes, false, "Ignore saved answers and search again; default false."),
            p("cache_only", Kind::Yes, false, "Use only saved answers, however old; default false."),
        ] }),
        "part.supplier.attach" => Some(const { &[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("id", Kind::Whole, true, "Component item id on the sheet."),
            p("mpn", Kind::Text, true, "Manufacturer part number."),
            p("lcsc", Kind::Text, true, "LCSC part number, such as \"C6186\"."),
            p("manufacturer", Kind::Text, false, "Manufacturer name; default unchanged."),
            p("datasheet", Kind::Text, false, "Datasheet link; default unchanged."),
        ] }),
        "part.new" => Some(const { &[
            p("id", Kind::Text, true, "New part id, without slashes."),
            p("prefix", Kind::Text, false, "Designator prefix such as \"U\" or \"R\"; default \"U\"."),
            p("description", Kind::Text, false, "Short description of the part; default empty."),
            p("mpn", Kind::Text, false, "Manufacturer part number; default empty."),
        ] }),
        "part.open" => Some(const { &[
            p("part", Kind::Text, false, "Library part id to open; give part or path."),
            p("path", Kind::Text, false, "Path to a .cclib file to open a part from; give part or path."),
            p("as", Kind::Text, false, "New id to open the part as; default the part's id, or <id>-EDIT for a built-in part."),
        ] }),
        "part.close" => Some(const { &[
            p("part", Kind::Text, true, "Open part id to close."),
        ] }),
        "part.get" => Some(const { &[
            p("part", Kind::Text, true, "Open part id to read."),
        ] }),
        "part.set" => Some(const { &[
            p("part", Kind::Text, true, "Open part id to change."),
            p("id", Kind::Text, false, "New part id; default unchanged."),
            p("prefix", Kind::Text, false, "Designator prefix such as \"R\" or \"U\"; default unchanged."),
            p("value", Kind::Text, false, "Value parameter; default unchanged."),
            p("mpn", Kind::Text, false, "Manufacturer part number; default unchanged."),
            p("manufacturer", Kind::Text, false, "Manufacturer name; default unchanged."),
            p("description", Kind::Text, false, "Description; default unchanged."),
            p("datasheet", Kind::Text, false, "Datasheet link; default unchanged."),
            p("footprint", Kind::Text, false, "New name for this part's footprint; default unchanged."),
        ] }),
        "part.param.set" => Some(const { &[
            p("part", Kind::Text, true, "Open part id to change."),
            p("name", Kind::Text, false, "Parameter name; give with value, or use params."),
            p("value", Kind::Text, false, "Parameter value; give with name, or use params."),
            p("params", Kind::Any, false, "Object of parameter names to values; default none."),
        ] }),
        "part.param.remove" => Some(const { &[
            p("part", Kind::Text, true, "Open part id to change."),
            p("name", Kind::Text, true, "Parameter name to remove, in any case."),
        ] }),
        "part.save" => Some(const { &[
            p("part", Kind::Text, true, "Open part id to save."),
            p("path", Kind::Text, false, "Path of the .cclib file to save into; default the file it came from or the project's library."),
            p("allow_duplicate_mpn", Kind::Yes, false, "Save even when another part in the file has the same MPN; default false."),
        ] }),
        "part.compare_land_pattern" => Some(const { &[
            p("part", Kind::Text, true, "Part id to compare against its recorded land pattern."),
        ] }),
        "part.rename" => Some(const { &[
            p("part", Kind::Text, true, "Part id to rename."),
            p("to", Kind::Text, true, "New part name."),
        ] }),
        "part.copy" => Some(const { &[
            p("part", Kind::Text, true, "Part id to copy."),
            p("to", Kind::Text, false, "New part name; default the part's name with _1 after it."),
        ] }),
        "part.delete" => Some(const { &[
            p("part", Kind::Text, true, "Part id to remove from its library."),
        ] }),
        "part.footprint.origin" => Some(const { &[
            p("part", Kind::Text, true, "Open part id to change."),
            p("at", Kind::Point, false, "Point [x, y] that becomes the origin; give at or to."),
            p("to", Kind::Choice(&["centre", "center", "pin1", "pad1", "1"]), false, "Point to use as the origin: \"centre\" (middle of the pads) or \"pin1\" (pad 1); give at or to."),
        ] }),
        "part.footprint.users" => Some(const { &[
            p("part", Kind::Text, true, "Open part id to check."),
        ] }),
        "part.item.move" => Some(const { &[
            p("part", Kind::Text, true, "Open part id to change."),
            p("by", Kind::Point, true, "How far to move them [dx, dy]."),
            p("unit", Kind::Whole, false, "Unit number from 1 of a multi-unit part; default 1."),
            p("pins", Kind::Any, false, "List of pin numbers, or objects {pin, index} for one row; default none."),
            p("shapes", Kind::Any, false, "List of symbol shape indexes; default none."),
            p("pads", Kind::Any, false, "List of pad names; default none."),
            p("ids", Kind::Any, false, "List of footprint item ids; default none."),
        ] }),
        "part.item.remove" => Some(const { &[
            p("part", Kind::Text, true, "Open part id to change."),
            p("unit", Kind::Whole, false, "Unit number from 1 of a multi-unit part; default 1."),
            p("pins", Kind::Any, false, "List of pin numbers, or objects {pin, index} for one row; default none."),
            p("shapes", Kind::Any, false, "List of symbol shape indexes; default none."),
            p("pads", Kind::Any, false, "List of pad names; default none."),
            p("ids", Kind::Any, false, "List of footprint item ids; default none."),
        ] }),
        _ => None,
    }
}
