//! Parameter lists; see the parent module.

use super::{Kind, Param, p};

pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
        "export.altium" => Some(const { &[
            p("dir", Kind::Text, true, "Folder to write the Altium files into."),
            p("source", Kind::Text, false, "Original Altium project or document to start from; default the file the design was imported from."),
            p("new_files", Kind::Yes, false, "Write new files from this design alone; default false."),
        ] }),
        "library.export.altium" => Some(const { &[
            p("dir", Kind::Text, true, "Folder to write the Altium library into."),
            p("parts", Kind::Any, false, "List of part ids to write; default the project's own library parts."),
            p("library", Kind::Text, false, "Path of a .cclib file to write every part from; default the project's library."),
            p("name", Kind::Text, false, "Base name of the two library files; default the project's name."),
        ] }),
        "export.nc_drill" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("dir", Kind::Text, false, "Folder to write the files into, relative to the project's folder; default \"Project Outputs\"."),
            p("units", Kind::Choice(&["mm", "mil", "mils"]), false, "Units, mm or mil; default mm."),
            p("absolute", Kind::Yes, false, "Measure from the board's absolute zero instead of its user origin; default false."),
            p("export_anyway", Kind::Yes, false, "Write the files even when the Altium import could not hold a pad, via or hole; default false."),
            p("preview", Kind::Yes, false, "List the files without writing them; default false."),
        ] }),
        "export.pick_and_place" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("dir", Kind::Text, false, "Folder to write the files into, relative to the project's folder; default \"Project Outputs\"."),
            p("units", Kind::Choice(&["mm", "mil", "mils"]), false, "Units, mm or mil; default mm."),
            p("absolute", Kind::Yes, false, "Measure from the board's absolute zero instead of its user origin; default false."),
            p("export_anyway", Kind::Yes, false, "Write the files even when the Altium import could not hold a pad, via or hole; default false."),
            p("preview", Kind::Yes, false, "List the files without writing them; default false."),
        ] }),
        "export.netlist" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("dir", Kind::Text, false, "Folder to write the files into, relative to the project's folder; default \"Project Outputs\"."),
            p("units", Kind::Choice(&["mm", "mil", "mils"]), false, "Units, mm or mil; default mm."),
            p("absolute", Kind::Yes, false, "Measure from the board's absolute zero instead of its user origin; default false."),
            p("export_anyway", Kind::Yes, false, "Write the files even when the Altium import could not hold a pad, via or hole; default false."),
            p("preview", Kind::Yes, false, "List the files without writing them; default false."),
        ] }),
        "reports.test_point_report" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("dir", Kind::Text, false, "Folder to write the files into, relative to the project's folder; default \"Project Outputs\"."),
            p("units", Kind::Choice(&["mm", "mil", "mils"]), false, "Units, mm or mil; default mm."),
            p("absolute", Kind::Yes, false, "Measure from the board's absolute zero instead of its user origin; default false."),
            p("export_anyway", Kind::Yes, false, "Write the files even when the Altium import could not hold a pad, via or hole; default false."),
            p("preview", Kind::Yes, false, "List the files without writing them; default false."),
        ] }),
        "reports.fab_files" => Some(const { &[
            p("path", Kind::Text, true, "Path of a zip, folder or Gerber or drill file, relative to the project's folder."),
        ] }),
        "reports.silkscreen_cut" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("limit", Kind::Whole, false, "Most strokes to list, 0 for all; default 500."),
        ] }),
        "library.generate.standard" => Some(const { &[
            p("out", Kind::Text, true, "Folder to write the library into."),
            p("only", Kind::Any, false, "List of family path prefixes to write; default all."),
        ] }),
        "library.search" => Some(const { &[
            p("query", Kind::Text, false, "Words to search for in ids, part numbers, descriptions and parameters; default none."),
            p("package", Kind::Text, false, "Word of the footprint name to match; default any."),
            p("category", Kind::Text, false, "Category to match, such as Resistor or Capacitor; default any."),
            p("trust", Kind::Choice(&["verified", "reference-checked", "reference_checked", "unverified"]), false, "Trust level to match; default any."),
            p("has_mpn", Kind::Yes, false, "Only parts with a part number; default any."),
            p("params", Kind::Any, false, "Object of parameter names and values to match; default none."),
            p("limit", Kind::Whole, false, "Most parts to return; default 25."),
            p("pins", Kind::Yes, false, "Include the pin list; default false."),
        ] }),
        _ => None,
    }
}
