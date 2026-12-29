//! Parameter lists; see the parent module.

use super::{Kind, Param, p};

pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
        "pcb.board.add" => Some(const { &[
            p("name", Kind::Text, true, "Name for the new board."),
        ] }),
        "pcb.component.place" => Some(const { &[
            p("board", Kind::Whole, true, "Board index."),
            p("designator", Kind::Text, true, "Designator of the component, such as \"R1\"."),
            p("at", Kind::Point, true, "New position [x, y]."),
            p("rotation", Kind::Angle, false, "Rotation in degrees counter-clockwise; default the part's current rotation."),
            p("bottom", Kind::Yes, false, "Put the part on the bottom side; default keep the current side."),
        ] }),
        "pcb.board.cutout" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("index", Kind::Whole, false, "Cutout index from the list; needed to move, reshape or delete one."),
            p("by", Kind::Point, false, "Move the cutout by [dx, dy]."),
            p("points", Kind::Points, false, "New corners [x, y] of the cutout."),
            p("delete", Kind::Yes, false, "Remove the cutout; default false."),
        ] }),
        "pcb.design.board_shape.define_from_selected_objects" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("items", Kind::Any, false, "List of object ids; default the selection."),
        ] }),
        "pcb.design.board_shape.create_primitives_from_board_shape" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("layer", Kind::Layer, false, "Layer for the new lines and arcs; default mechanical1."),
            p("width", Kind::Length, false, "Line width; default 0.1 mm."),
        ] }),
        "pcb.board.split_line.add" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("a", Kind::Point, true, "Start point [x, y], outside one edge of the board."),
            p("b", Kind::Point, true, "End point [x, y], outside the other edge."),
        ] }),
        "pcb.board.split_line.remove" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("id", Kind::Whole, false, "Split line id; give this or at."),
            p("at", Kind::Point, false, "Point [x, y] on the split line to remove; give this or id."),
        ] }),
        "pcb.board.region.set" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("at", Kind::Point, true, "Point [x, y] inside the region to name."),
            p("name", Kind::Text, false, "New region name, such as \"Flex\"; default keep the current name."),
            p("layer_stack", Kind::Choice(&["Board Layer Stack"]), false, "Layer stack name; default keep the current one."),
        ] }),
        "pcb.board.regions" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
        ] }),
        "pcb.design.board_shape.move_board_shape" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("by", Kind::Point, true, "How far to move [dx, dy]."),
        ] }),
        _ => None,
    }
}
