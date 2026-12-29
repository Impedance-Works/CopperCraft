//! Parameter lists; see the parent module.

#[allow(unused_imports)]
use super::{Kind, Param, p};

pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
        "sch.place.manual_junction" => Some(const { &[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("at", Kind::Point, true, "Junction position [x, y]."),
        ] }),
        "sch.tools.annotate" => Some(const { &[
            p("order", Kind::Choice(&["up_then_across", "down_then_across", "across_then_up", "across_then_down"]), false, "Order to number parts in; default \"across_then_down\"."),
            p("start_index", Kind::Whole, false, "First number to give; default 1."),
            p("suffix", Kind::Text, false, "Letters after each number, such as \"A\"; default none."),
            p("sheets", Kind::Any, false, "List of sheet indices to annotate; default every sheet."),
            p("only", Kind::Choice(&["unannotated", "all", "reset"]), false, "\"unannotated\" numbers parts ending in \"?\", \"all\" numbers every unlocked part, \"reset\" clears numbers; default \"unannotated\"."),
            p("preview", Kind::Yes, false, "Show the changes without applying them; default false."),
        ] }),
        "sch.place.no_erc" => Some(const { &[
            p("pin", Kind::Pin, false, "Pin to mark, such as \"J1.A8\"; default none."),
            p("sheet", Kind::Whole, false, "Sheet index for `at`; default 0 when `at` is given."),
            p("at", Kind::Point, false, "Where to put the marker [x, y]; give it when not marking a `pin`."),
            p("violation", Kind::Any, false, "ERC kind or list of kinds to suppress, such as \"pin_conflict\"; default all at that spot."),
        ] }),
        "sch.place.parameter" => Some(const { &[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("at", Kind::Point, true, "Text position [x, y]."),
            p("name", Kind::Text, true, "Parameter name, one word such as \"Approved\"."),
            p("value", Kind::Text, false, "Value to set; needed when the sheet has no such parameter yet."),
            p("size", Kind::Length, false, "Text height; default 1.8mm."),
        ] }),
        "sch.tools.annotation.reset_schematic_designators" => Some(&[]),
        "sch.tools.annotation.reset_duplicate_schematic_designators" => Some(&[]),
        "sch.tools.annotation.force_annotate_all_schematics" => Some(const { &[
            p("order", Kind::Choice(&["up_then_across", "down_then_across", "across_then_up", "across_then_down"]), false, "Order to number parts in; default \"across_then_down\"."),
            p("start_index", Kind::Whole, false, "First number to give; default 1."),
            p("suffix", Kind::Text, false, "Letters after each number, such as \"A\"; default none."),
            p("sheets", Kind::Any, false, "List of sheet indices to annotate; default every sheet."),
            p("only", Kind::Any, false, "Ignored: the command always numbers every part as \"all\"."),
            p("preview", Kind::Yes, false, "Show the changes without applying them; default false."),
        ] }),
        "sch.place.drawing_tools.line" => Some(const { &[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("points", Kind::Points, true, "Line corners [x, y]; at least two."),
            p("width", Kind::Length, false, "Line width; default 10mil."),
        ] }),
        "sch.place.drawing_tools.rectangle" => Some(const { &[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("a", Kind::Point, true, "One corner [x, y]."),
            p("b", Kind::Point, true, "Opposite corner [x, y]."),
            p("width", Kind::Length, false, "Outline width; default 10mil."),
            p("filled", Kind::Yes, false, "Fill the rectangle pale blue; default false."),
        ] }),
        "sch.place.drawing_tools.rounded_rectangle" => Some(const { &[
            p("sheet", Kind::Whole, true, "Sheet index."),
            p("a", Kind::Point, true, "One corner [x, y]."),
            p("b", Kind::Point, true, "Opposite corner [x, y]."),
            p("radius", Kind::Length, false, "Corner radius; default 100mil."),
            p("width", Kind::Length, false, "Outline width; default 10mil."),
            p("filled", Kind::Yes, false, "Fill the rectangle pale blue; default false."),
        ] }),
        _ => None,
    }
}
