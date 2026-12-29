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
        "export.gerbers" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("dir", Kind::Text, true, "Folder to write the files into."),
            p("stem", Kind::Text, false, "File name stem; default the board's name."),
            p("mechanical", Kind::Any, false, "List of mechanical layer numbers to plot instead; default the layers with objects on them."),
            p("absolute", Kind::Yes, false, "Measure from the board's absolute zero instead of its user origin; default false."),
            p("export_anyway", Kind::Yes, false, "Write the files even when the Altium import could not hold a pad, via or hole; default false."),
            p("preview", Kind::Yes, false, "List the files without writing them; default false."),
        ] }),
        "outjob.run" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("dir", Kind::Text, false, "Folder to write the outputs into; default the project's Project Outputs folder."),
            p("job", Kind::Text, false, "Export Set file to run; default the built-in one."),
            p("only", Kind::Text, false, "Name of one container or output to run; default all."),
            p("export_anyway", Kind::Yes, false, "Write the outputs even when there are errors; default false."),
        ] }),
        "outjob.setup" => Some(const { &[
            p("kind", Kind::Choice(&["gerber", "nc_drill"]), true, "Output kind, gerber or nc_drill."),
            p("job", Kind::Text, false, "Export Set file; default the first Export Set in the project."),
        ] }),
        "outjob.output.add" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
            p("kind", Kind::Choice(&["gerber", "nc_drill", "gerber_job", "fab_notes", "fab_drawing_pdf", "ipc2581", "pick_and_place", "assembly_pdf", "schematic_pdf", "step", "bom", "netlist", "drc_report", "erc_report", "design_check"]), true, "Output kind to add."),
            p("name", Kind::Text, false, "Name of the new output; default the kind's usual name."),
            p("container", Kind::Text, false, "Container to add it to; default the container for its group."),
        ] }),
        "outjob.output.delete" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
            p("output", Kind::Text, true, "Output as \"Container/Output\" or its name when only one container has it."),
        ] }),
        "outjob.output.rename" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
            p("output", Kind::Text, true, "Output as \"Container/Output\" or its name when only one container has it."),
            p("name", Kind::Text, true, "New output name, unique in its container and with no `/`."),
        ] }),
        "outjob.output.move" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
            p("output", Kind::Text, true, "Output as \"Container/Output\" or its name when only one container has it."),
            p("by", Kind::Whole, true, "How many places to move it, -1 for up one and 1 for down one."),
        ] }),
        "outjob.output.enable" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
            p("output", Kind::Text, true, "Output as \"Container/Output\" or its name when only one container has it."),
            p("enabled", Kind::Yes, true, "Whether the output is on."),
        ] }),
        "outjob.output.set" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
            p("output", Kind::Text, true, "Output as \"Container/Output\" or its name when only one container has it."),
            p("settings", Kind::Any, true, "Object of setting names and values to change."),
        ] }),
        "outjob.output.link" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
            p("output", Kind::Text, true, "Output as \"Container/Output\" or its name when only one container has it."),
            p("container", Kind::Text, true, "Container to write the output into."),
        ] }),
        "outjob.output.source" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
            p("output", Kind::Text, true, "Output as \"Container/Output\" or its name when only one container has it."),
            p("source", Kind::Text, false, "Board name, or null for the board the job runs for; default the job's board."),
        ] }),
        "outjob.container.add" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
            p("kind", Kind::Choice(&["folder", "folder_structure", "zip"]), true, "Container kind, folder or zip."),
            p("name", Kind::Text, false, "Name of the new container; default the kind's name."),
        ] }),
        "outjob.container.set" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
            p("container", Kind::Text, true, "Name of the container to change."),
            p("name", Kind::Text, false, "New container name."),
            p("folder", Kind::Text, false, "Folder under Project Outputs to write into."),
            p("zip", Kind::Yes, false, "Write one zip file instead of a folder."),
        ] }),
        "outjob.container.delete" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
            p("container", Kind::Text, true, "Name of the container to delete."),
        ] }),
        "outjob.undo" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
        ] }),
        "outjob.redo" => Some(const { &[
            p("job", Kind::Text, true, "Export Set file, relative to the project's folder."),
        ] }),
        "export.kicad" => Some(const { &[
            p("dir", Kind::Text, true, "Folder to write the KiCad project into."),
            p("name", Kind::Text, false, "Base name of the KiCad files; default the project's name."),
            p("export_anyway", Kind::Yes, false, "Write the files even when the Altium import could not hold a pad, via or hole; default false."),
            p("preview", Kind::Yes, false, "List the files without writing them; default false."),
        ] }),
        "library.create_part" => Some(const { &[
            p("mpn", Kind::Text, true, "Manufacturer part number."),
            p("id", Kind::Text, false, "Part id; default made from the manufacturer part number."),
            p("manufacturer", Kind::Text, false, "Manufacturer name; default empty."),
            p("description", Kind::Text, false, "Description of the part; default empty."),
            p("value", Kind::Text, false, "Value parameter; default empty."),
            p("prefix", Kind::Text, false, "Designator prefix such as R or U; default taken from the part."),
            p("datasheet", Kind::Text, false, "Datasheet URL; default empty."),
            p("params", Kind::Any, false, "List of {name, value} params or an object of parameter values; default none."),
            p("pins", Kind::Any, false, "List of pins as [{number, name, type}]; default none."),
            p("pins_csv", Kind::Text, false, "Pin table pasted from a datasheet, used when pins is empty; default none."),
            p("footprint", Kind::Any, false, "Footprint generator object or library part id to copy; needed."),
            p("replace", Kind::Yes, false, "Replace an existing part with the same id; default false."),
            p("library", Kind::Text, false, "Pinned library name to add the part to; default the project's library."),
            p("file", Kind::Text, false, "Library file in a folder library; default the library's own."),
        ] }),
        "library.import.kicad" => Some(const { &[
            p("symbols", Kind::Any, true, "Path or list of paths of .kicad_sym files or folders of them."),
            p("footprints", Kind::Any, false, "Path or list of paths of .pretty footprint folders."),
            p("out", Kind::Text, false, "Library file to add the parts to; default the project's own library."),
            p("only", Kind::Any, false, "List of symbol names to import; default all."),
            p("footprint", Kind::Text, false, "Footprint name for symbols that name none; default the symbol's own."),
        ] }),
        "library.import.altium" => Some(const { &[
            p("files", Kind::Any, true, "Path or list of paths of Altium library or design files."),
            p("out", Kind::Text, false, "Library file to add the parts to; default the project's own library."),
            p("only", Kind::Any, false, "List of symbol references to import; default all."),
        ] }),
        _ => None,
    }
}
