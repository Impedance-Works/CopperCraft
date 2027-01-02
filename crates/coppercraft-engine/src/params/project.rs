//! Parameter lists; see the parent module.

use super::{Kind, Param, p};

pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
        "project.save_kicad" => Some(const { &[
            p("source", Kind::Text, false, "The KiCad project (.kicad_pro) the design came from; default the one it was imported from."),
            p("even_if_open", Kind::Yes, false, "Write a file KiCad has open (a lock file is beside it) anyway; default false."),
        ] }),
        "project.new" => Some(const { &[
            p("name", Kind::Text, true, "Project name."),
            p("font", Kind::Text, false, "\"stroke\" or a bundled TrueType family such as Inter or Roboto; default \"stroke\"."),
            p("bold", Kind::Yes, false, "Bold TrueType text; default false."),
            p("italic", Kind::Yes, false, "Italic TrueType text; default false."),
        ] }),
        "project.open" => Some(const { &[
            p("path", Kind::Text, true, "Path to a .ccprj, .ccsch or .ccpcb file."),
            p("restore", Kind::Yes, false, "Put the newest hidden copy back after a save stopped halfway; default false."),
        ] }),
        "project.save" => Some(const { &[
            p("path", Kind::Text, false, "A .ccprj file or a folder to save to; default where it was opened from."),
            p("overwrite", Kind::Yes, false, "Replace existing files at the destination; default false."),
        ] }),
        "project.summary" => Some(&[]),
        "project.font" => Some(const { &[
            p("font", Kind::Text, false, "\"stroke\" or a bundled TrueType family; default the current font."),
            p("bold", Kind::Yes, false, "Bold TrueType text; default unchanged."),
            p("italic", Kind::Yes, false, "Italic TrueType text; default unchanged."),
            p("documents", Kind::Yes, false, "Apply to every existing sheet and board; default true."),
        ] }),
        "inspect.list" => Some(const { &[
            p("sheet", Kind::Whole, false, "Sheet index; default none, listing a board instead."),
            p("board", Kind::Whole, false, "Board index; default 0 when no sheet is given."),
            p("limit", Kind::Whole, false, "Most objects to list; default 50."),
        ] }),
        "project.import_altium" => Some(const { &[
            p("path", Kind::Text, true, "Path to a .PrjPcb, .SchDoc or .PcbDoc file."),
        ] }),
        "project.altium_changes" => Some(&[]),
        "project.find_altium" => Some(const { &[
            p("source", Kind::Text, true, "Path to the .PrjPcb, .SchDoc or .PcbDoc file, or the folder it is in."),
        ] }),
        "project.reload_altium" => Some(const { &[
            p("keep", Kind::Yes, false, "Keep the changes made here; needed when something was changed here. When a sheet made here may be one Altium has in another place, true keeps it beside Altium's and false loads Altium's and drops it."),
            p("from_export", Kind::Yes, false, "Whether Altium's files come from the last export.altium; only needed when project.altium_changes asks."),
        ] }),
        "inspect.pins" => Some(const { &[
            p("designator", Kind::Text, true, "Component designator, such as \"R1\"."),
        ] }),
        "design.netlist" => Some(&[]),
        "project.discard_changes" => Some(const { &[
            p("documents", Kind::Any, false, "List of sheet and board names or ids to put back; default none."),
            p("remove_unsaved", Kind::Yes, false, "Take out a document that was never saved; default false."),
            p("symbols", Kind::Any, false, "List of open part ids to put their symbols back; default none."),
            p("footprints", Kind::Any, false, "List of open part ids to put their footprints back; default none."),
        ] }),
        "design.check" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("variant", Kind::Text, false, "Variant name to check; default the active variant."),
            p("limit", Kind::Whole, false, "Most problems to list per check, 0 for all; default 50."),
        ] }),
        "project.add_template" => Some(const { &[
            p("kind", Kind::Text, true, "Template kind: \"outjob\" or \"rules\"."),
            p("name", Kind::Text, true, "Template name, such as \"JLCPCB 2-layer\"."),
            p("board", Kind::Whole, false, "Board index for a rules template; default 0."),
        ] }),
        "template.outjob.custom" => Some(const { &[
            p("name", Kind::Text, false, "Export set name; default \"Custom\"."),
        ] }),
        "project.navigator" => Some(const { &[
            p("view", Kind::Choice(&["hierarchy", "flattened", "sheets"]), false, "How the hierarchy is shown; default \"hierarchy\"."),
            p("sheet", Kind::Whole, false, "Limit components and nets to one sheet; default all sheets."),
        ] }),
        "project.import_kicad" => Some(const { &[
            p("path", Kind::Text, true, "Path to a .kicad_pro, .kicad_pcb, .kicad_sch file or its folder; files over 1 GB are refused before reading."),
        ] }),
        "project.compare_kicad" => Some(const { &[
            p("a", Kind::Text, true, "Folder or file of the first KiCad project; files over 1 GB are refused before reading."),
            p("b", Kind::Text, true, "Folder or file of the second KiCad project; files over 1 GB are refused before reading."),
        ] }),
        "project.variant.list" => Some(&[]),
        "project.variant.add" => Some(const { &[
            p("name", Kind::Text, true, "Variant name, such as \"Lite\"."),
            p("from", Kind::Any, false, "Variant name or index to copy; default a variant with every part fitted."),
            p("active", Kind::Yes, false, "Make it the active variant; default false."),
        ] }),
        "project.variant.rename" => Some(const { &[
            p("variant", Kind::Any, true, "Variant name or index."),
            p("name", Kind::Text, true, "New variant name."),
        ] }),
        "project.variant.remove" => Some(const { &[
            p("variant", Kind::Any, true, "Variant name or index."),
        ] }),
        "project.variant.fit" => Some(const { &[
            p("variant", Kind::Any, false, "Variant name or index; default the active variant."),
            p("designators", Kind::Any, true, "Designator or list of designators, or [{\"part\": key}], such as \"R5\" or [\"R1\", \"R2\"]."),
            p("fitted", Kind::Yes, true, "True to fit the parts, false to leave them off."),
        ] }),
        "project.variant.set_flags" => Some(const { &[
            p("variant", Kind::Any, false, "Variant name or index; default the active variant."),
            p("designators", Kind::Any, true, "Designator or list of designators, or [{\"part\": key}], such as \"R5\" or [\"R1\", \"R2\"]."),
            p("in_bom", Kind::Yes, false, "False to leave the parts out of the bill of materials, true to put them back."),
            p("in_pos_files", Kind::Yes, false, "False to leave the parts out of the position files, true to put them back."),
            p("on_board", Kind::Yes, false, "False to mark the parts not on the board, true to put them back."),
        ] }),
        "project.variant.exclude" => Some(const { &[
            p("designators", Kind::Any, true, "Designator or list of designators, or [{\"part\": key}]."),
        ] }),
        "project.variant.set_active" => Some(const { &[
            p("variant", Kind::Any, false, "Variant name or index, or null for the base design; default the base design."),
        ] }),
        "project.variant.set_param" => Some(const { &[
            p("variant", Kind::Any, false, "Variant name or index; default the active variant."),
            p("designator", Kind::Any, true, "Part designator or {\"part\": key}."),
            p("name", Kind::Text, true, "Parameter name, such as Value or MPN."),
            p("value", Kind::Text, false, "Parameter value; default empty, which removes the override."),
        ] }),
        "project.variant.alternate" => Some(const { &[
            p("variant", Kind::Any, false, "Variant name or index; default the active variant."),
            p("designator", Kind::Any, true, "Part designator or {\"part\": key}."),
            p("part", Kind::Text, true, "Library part id to fit, or \"\" for the part itself."),
            p("confirm_footprint", Kind::Yes, false, "Confirm a part with a different footprint; default false."),
        ] }),
        "project.variant.update" => Some(const { &[
            p("changes", Kind::Any, true, "List of changes, each with a command id and its params; params may be left out when the change takes none."),
        ] }),
        "project.change_orders" => Some(const { &[
            p("limit", Kind::Whole, false, "Most change orders to list; default 20."),
            p("number", Kind::Whole, false, "Change order number to show in full; default none, listing them all."),
        ] }),
        "vcs.init" => Some(const { &[
            p("path", Kind::Text, false, "Folder to make a git repository; default the project's folder."),
        ] }),
        "vcs.status" => Some(&[]),
        "vcs.commit" => Some(const { &[
            p("message", Kind::Text, true, "What changed in this revision."),
        ] }),
        "vcs.log" => Some(const { &[
            p("limit", Kind::Whole, false, "Most revisions to list; default 20."),
        ] }),
        "vcs.diff" => Some(const { &[
            p("from", Kind::Text, false, "Revision to compare from, such as HEAD; default HEAD."),
            p("to", Kind::Text, false, "Revision to compare to; default the design as it is now."),
        ] }),
        "vcs.open" => Some(const { &[
            p("rev", Kind::Text, true, "Revision id, tag or HEAD~1 to open."),
        ] }),
        "vcs.discard" => Some(&[]),
        "vcs.tag" => Some(const { &[
            p("name", Kind::Text, true, "Tag name, such as \"v1.0\"."),
            p("rev", Kind::Text, false, "Revision to tag; default the last revision."),
        ] }),
        "vcs.remote.set" => Some(const { &[
            p("url", Kind::Text, false, "Address or folder of the shared copy; empty removes it, omitted shows the current one."),
        ] }),
        "vcs.push" => Some(&[]),
        "vcs.pull" => Some(const { &[
            p("prefer", Kind::Choice(&["ours", "theirs"]), false, "Side to settle conflicts with; default leave them for review."),
        ] }),
        "vcs.release" => Some(const { &[
            p("name", Kind::Text, true, "Release name, such as \"v1.0\"."),
            p("notes", Kind::Text, false, "Notes for the revision message; default none."),
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("job", Kind::Text, false, "Export set file to run; default the project's only export set or the default fab set."),
            p("export_anyway", Kind::Yes, false, "Run the export set even with errors in it; default false."),
        ] }),
        "vcs.releases" => Some(&[]),
        "project.recover" => Some(const { &[
            p("path", Kind::Text, false, "Path of the project to recover; default the open project."),
            p("discard", Kind::Yes, false, "Throw the autosave away instead of restoring it; default false."),
        ] }),
        "project.save_as" => Some(const { &[
            p("path", Kind::Text, true, "A .ccprj file or a folder for <name>.ccprj."),
            p("overwrite", Kind::Yes, false, "Replace existing files at the path; default false."),
        ] }),
        "project.save_copy" => Some(const { &[
            p("path", Kind::Text, true, "A .ccprj file or a folder for <name>.ccprj."),
            p("overwrite", Kind::Yes, false, "Replace existing files at the path; default false."),
        ] }),
        "project.add_existing_to_project" => Some(const { &[
            p("path", Kind::Text, true, "Path to a .ccsch, .ccpcb, .ccprj or .cclib file."),
        ] }),
        "preferences.device_sheets" => Some(const { &[
            p("folders", Kind::Any, false, "List of folder paths to search; default the list is left unchanged."),
        ] }),
        "project.logo" => Some(const { &[
            p("path", Kind::Text, false, "Path to a PNG image; needed unless clear is true."),
            p("clear", Kind::Yes, false, "Remove the company logo; default false."),
        ] }),
        _ => None,
    }
}
