//! Parameter lists; see the parent module.

use super::{Kind, Param, p};

pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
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
            p("keep", Kind::Yes, false, "Keep the changes made here; needed when something was changed here."),
            p("from_export", Kind::Yes, false, "Whether Altium's files come from the last export.altium; only needed when project.altium_changes asks."),
        ] }),
        _ => None,
    }
}
