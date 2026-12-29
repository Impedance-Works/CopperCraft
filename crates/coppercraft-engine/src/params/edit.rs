//! Parameter lists; see the parent module.

#[allow(unused_imports)]
use super::{Kind, Param, p};

pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
        "edit.undo" => Some(const { &[
            p("steps", Kind::Whole, false, "How many changes to undo; default 1."),
        ] }),
        "edit.redo" => Some(const { &[
            p("steps", Kind::Whole, false, "How many changes to redo; default 1."),
        ] }),
        "edit.select" => Some(const { &[
            p("items", Kind::Any, true, "List of objects as [{in: \"sheet\"|\"board\"|\"part\", ...}]; empty clears the selection."),
        ] }),
        "edit.delete" => Some(const { &[
            p("items", Kind::Any, false, "List of objects as [{in: \"sheet\"|\"board\"|\"part\", ...}]; default the selection."),
        ] }),
        "edit.rotate" => Some(const { &[
            p("items", Kind::Any, false, "List of objects as [{in: \"sheet\"|\"board\"|\"part\", ...}]; default the selection."),
            p("angle", Kind::Angle, false, "Rotation in degrees counter-clockwise; default 90."),
            p("about", Kind::Point, false, "Point to rotate about [x, y]; default the middle of the items."),
        ] }),
        "edit.history" => Some(const { &[] }),
        "edit.change" => Some(const { &[
            p("sheet", Kind::Whole, false, "Schematic sheet index; default the selection's sheet, else 0."),
            p("board", Kind::Whole, false, "Board index; default the selection's board, else 0."),
            p("at", Kind::Point, false, "Point to pick the object under [x, y]; needed with no item."),
            p("item", Kind::Any, false, "Object as {in: \"sheet\"|\"board\"|\"part\", ...}; needed with no at."),
            p("tolerance", Kind::Length, false, "How near the point at picks an object; default 0.5mm."),
        ] }),
        "edit.copy_as_text" => Some(const { &[
            p("items", Kind::Any, false, "List of objects as [{in: \"sheet\"|\"board\"|\"part\", ...}]; default the selection."),
        ] }),
        "edit.select.selected_net_labels" => Some(const { &[] }),
        "edit.deselect.all_on_current_document" => Some(const { &[
            p("sheets", Kind::Any, false, "List of schematic sheet indexes to clear; default none."),
            p("boards", Kind::Any, false, "List of board indexes to clear; default none."),
            p("sheet", Kind::Whole, false, "Schematic sheet index to clear; default none; give a sheet or board."),
            p("board", Kind::Whole, false, "Board index to clear; default none; give a sheet or board."),
        ] }),
        "edit.deselect.all_open_documents" => Some(const { &[
            p("sheets", Kind::Any, false, "List of schematic sheet indexes to clear; default none."),
            p("boards", Kind::Any, false, "List of board indexes to clear; default none."),
            p("sheet", Kind::Whole, false, "Schematic sheet index to clear; default none; give a sheet or board."),
            p("board", Kind::Whole, false, "Board index to clear; default none; give a sheet or board."),
        ] }),
        _ => None,
    }
}
