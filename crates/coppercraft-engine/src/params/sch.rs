//! Parameter lists; see the parent module.

use super::{Kind, Param, p};

pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
        "sch.sheet.add" => Some(const { &[
            p("name", Kind::Text, true, "Sheet name."),
            p("size", Kind::Text, false, "Paper size, such as A4 or Letter; default A4."),
            p("orientation", Kind::Text, false, "Landscape or portrait; default landscape."),
            p("template", Kind::Text, false, "Border and title block template name; default Column."),
            p("width", Kind::Length, false, "Sheet width; default the paper size's."),
            p("height", Kind::Length, false, "Sheet height; default the paper size's."),
            p("x_zones", Kind::Whole, false, "Number of zones across; default the template's."),
            p("y_zones", Kind::Whole, false, "Number of zones down; default the template's."),
            p("margin", Kind::Length, false, "Zone strip width; default the template's."),
            p("border_color", Kind::Any, false, "Border color as #RRGGBB or null; default the template's."),
            p("sheet_color", Kind::Any, false, "Sheet color as #RRGGBB or null; default the usual cream."),
            p("show_border", Kind::Yes, false, "Draw the border lines; default true."),
            p("show_zones", Kind::Yes, false, "Draw the zone numbers and letters; default true."),
            p("font", Kind::Text, false, "Font for pin names and numbers; default stroke."),
            p("font_size", Kind::Length, false, "Font size; default the template's."),
            p("title", Kind::Text, false, "Title block title; default empty."),
            p("subtitle", Kind::Text, false, "Title block subtitle; default empty."),
            p("notes", Kind::Any, false, "List of numbered notes; default none."),
            p("revisions", Kind::Any, false, "List of {rev, date, note, by} revisions, oldest first; default none."),
            p("rev", Kind::Text, false, "Revision; default empty."),
            p("drawn_by", Kind::Text, false, "Drawn by; default empty."),
            p("checked_by", Kind::Text, false, "Checked by; default empty."),
            p("number", Kind::Text, false, "Document number; default empty."),
            p("date", Kind::Text, false, "Date; default empty."),
            p("company", Kind::Text, false, "Company; default empty."),
            p("params", Kind::Any, false, "List of {name, value} sheet parameters; default none."),
            p("remove_params", Kind::Any, false, "List of sheet parameter names to remove; default none."),
        ] }),
        "sch.set_param" => Some(const { &[
            p("sheet", Kind::Whole, false, "Sheet index; default 0."),
            p("id", Kind::Whole, false, "Object id of the component."),
            p("designator", Kind::Text, false, "Designator of the component on any sheet, such as \"R1\"."),
            p("name", Kind::Text, true, "Parameter name, such as Value or Designator."),
            p("value", Kind::Text, true, "Parameter value."),
        ] }),
        "sch.component.not_on_board" => Some(const { &[
            p("designators", Kind::Any, true, "List of designators of parts not on the board."),
            p("clear", Kind::Yes, false, "Put the parts back on the board; default false."),
            p("type", Kind::Text, false, "Component type to set, such as Graphical or Mechanical."),
        ] }),
        "sch.update_from_pcb" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("preview", Kind::Yes, false, "Only list the changes; default false."),
            p("leave_out", Kind::Any, false, "List of change ids or kinds to leave out; default none."),
        ] }),
        "sch.back_annotate" => Some(const { &[
            p("board", Kind::Whole, false, "Board index to take designators from; default 0."),
            p("mapping", Kind::Any, false, "List of {from, to} designator pairs."),
            p("file", Kind::Text, false, "Path to a file of Current New designator pairs."),
            p("preview", Kind::Yes, false, "Only return the change list; default false."),
        ] }),
        "sch.part.switch" => Some(const { &[
            p("sheet", Kind::Whole, false, "Sheet index of the component, with id."),
            p("id", Kind::Whole, false, "Object id of the component, with sheet."),
            p("designator", Kind::Text, false, "Designator as drawn, such as \"U1A\"."),
            p("unit", Kind::Any, false, "Unit number from 1, \"next\" or \"previous\"; default \"next\"."),
        ] }),
        "sch.connect" => Some(const { &[
            p("from", Kind::Pin, true, "Start pin, such as \"R1.2\"."),
            p("to", Kind::Any, true, "End pin, such as \"D1.2\", or a point [x, y]."),
            p("vertical_first", Kind::Yes, false, "Go vertical before horizontal; default false."),
        ] }),
        "sch.sheet.remove" => Some(const { &[
            p("sheet", Kind::Any, true, "Sheet index or name."),
            p("delete_file", Kind::Any, false, "Delete the sheet's file too, true, or a full path for a file outside the project; default false."),
        ] }),
        "sch.erc" => Some(const { &[
            p("show_not_reported", Kind::Yes, false, "Also list what the checks would report; default false."),
            p("show_suppressed", Kind::Yes, false, "Also list what No ERC markers waive; default false."),
        ] }),
        "sch.erc.options" => Some(&[]),
        _ => None,
    }
}
