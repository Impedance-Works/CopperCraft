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
        "pcb.design.netlist.edit_nets" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("add", Kind::Any, false, "List of new net names; default none."),
            p("rename", Kind::Any, false, "Object of old net name to new net name; default none."),
            p("pads", Kind::Any, false, "Object of pad name such as \"R1.1\" to net name, or null for no net; default none."),
            p("delete", Kind::Any, false, "List of net names to delete; default none."),
        ] }),
        "pcb.design.netlist.create_netlist_from_connected_copper" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
        ] }),
        "pcb.dimension.set" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("id", Kind::Whole, true, "Id of the dimension to change."),
            p("points", Kind::Points, false, "All corners [x, y] in the order the dimension kind takes; default keep them."),
            p("point", Kind::Any, false, "One point to move as [index, [x, y]]; default none."),
            p("angle", Kind::Angle, false, "Direction in degrees counter-clockwise; default keep the current angle."),
            p("offset", Kind::Length, false, "Line offset, arc radius or arm length; default keep it."),
            p("step", Kind::Length, false, "Spacing between dimensions; default keep it."),
            p("label_at", Kind::Any, false, "Point [x, y] for the label, or null to clear it; default keep it."),
            p("layer", Kind::Layer, false, "Layer for the dimension; default keep the current layer."),
            p("unit", Kind::Text, false, "Unit: mm, mil or in; default keep the current unit."),
            p("precision", Kind::Whole, false, "Decimals to show, 0 to 6; default keep it."),
            p("format", Kind::Text, false, "Number format: plain, unit or brackets; default keep it."),
            p("prefix", Kind::Text, false, "Text before the value; default keep it."),
            p("suffix", Kind::Text, false, "Text after the value; default keep it."),
            p("text_height", Kind::Length, false, "Text height; default keep it."),
            p("line_width", Kind::Length, false, "Line width; default keep it."),
            p("text", Kind::Text, false, "Text to show instead of the value, or \"\" for the measured value; default keep it."),
        ] }),
        "pcb.table.list" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
        ] }),
        "pcb.table.move" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("id", Kind::Whole, true, "Table id from pcb.table.list."),
            p("at", Kind::Point, false, "New top left corner [x, y]; give this or dx and dy."),
            p("dx", Kind::Length, false, "Distance to shift along X; give this or at."),
            p("dy", Kind::Length, false, "Distance to shift along Y; give this or at."),
            p("layer", Kind::Layer, false, "Non-copper layer to move the table to; default keep its layer."),
        ] }),
        "pcb.table.delete" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("id", Kind::Whole, true, "Table id from pcb.table.list."),
        ] }),
        "pcb.impedance" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("profile", Kind::Text, false, "Profile name; default list all profiles."),
        ] }),
        "pcb.impedance.profile" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("name", Kind::Text, true, "Profile name, such as \"90R USB\"."),
            p("target", Kind::Any, false, "Impedance to hit in ohms, as a number or a string such as \"90R\"; needed for a new profile."),
            p("differential", Kind::Yes, false, "Make it a differential pair; default keep it."),
            p("solder_mask", Kind::Yes, false, "Cover outer tracks with solder mask; default keep it."),
            p("gap", Kind::Any, false, "Fixed gap as a length, or null for the 0.15 mm default; default keep it."),
            p("gap_ratio", Kind::Any, false, "Gap as a multiple of the solved width, or null for the fixed gap; default keep it."),
            p("layer", Kind::Layer, false, "Signal layer to set the references for; default none."),
            p("top_ref", Kind::Layer, false, "Layer above to use as reference, or \"none\"; needs layer."),
            p("bottom_ref", Kind::Layer, false, "Layer below to use as reference, or \"none\"; needs layer."),
            p("off", Kind::Yes, false, "Leave the layer out of the profile; needs layer."),
            p("rename", Kind::Text, false, "New profile name; default keep it."),
        ] }),
        "pcb.impedance.delete" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("name", Kind::Text, true, "Profile name to remove."),
        ] }),
        "pcb.impedance.suggest" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
        ] }),
        "pcb.swap_pins" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("pins", Kind::Any, true, "Two pad names as [\"U1.3\", \"U1.4\"] on one part."),
        ] }),
        "pcb.component_links" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
        ] }),
        "pcb.component_link.set" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("component", Kind::Text, true, "Designator of the board component."),
            p("schematic", Kind::Text, false, "Designator of the schematic component; leave it out to remove the link."),
        ] }),
        "pcb.update_from_schematic" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("grid", Kind::Length, false, "Spacing of the origins of newly placed parts; default 0.5 mm."),
            p("preview", Kind::Yes, false, "List the changes without making them; default false."),
            p("leave_out", Kind::Any, false, "List of change ids or kinds to skip; default leave none out."),
        ] }),
        "pcb.outline.rect" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("a", Kind::Point, true, "One corner [x, y] of the rectangle."),
            p("b", Kind::Point, true, "The opposite corner [x, y]."),
            p("corner_radius", Kind::Length, false, "Corner radius; default 0 for sharp corners."),
        ] }),
        "pcb.drc" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("limit", Kind::Whole, false, "Most violations to list, or 0 for all; default the board's Board Options, 500."),
            p("areas", Kind::Yes, false, "Give the outline of the place at fault for each violation; default false."),
        ] }),
        "pcb.board.set" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("name", Kind::Text, true, "New board name."),
        ] }),
        "pcb.board.remove" => Some(const { &[
            p("board", Kind::Any, true, "Board index or name."),
            p("delete_file", Kind::Any, false, "True to move the file to the Trash at the next save, a full path to delete that file, or false; default false."),
        ] }),
        "pcb.component.set" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("designator", Kind::Text, false, "Designator of the part to change; give this or designators."),
            p("designators", Kind::Any, false, "List of designators to give the same properties to; give this or designator."),
            p("new_designator", Kind::Text, false, "New designator; default keep it."),
            p("comment", Kind::Text, false, "New comment; default keep it."),
            p("footprint", Kind::Text, false, "Library part id or footprint name; default keep it."),
            p("locked", Kind::Yes, false, "Lock or unlock the part; default keep it as it is."),
            p("layer", Kind::Text, false, "Side to put the part on, \"top\" or \"bottom\"; default keep it."),
            p("rotation", Kind::Angle, false, "Rotation in degrees counter-clockwise; default keep it."),
            p("x", Kind::Length, false, "New X position; default keep it."),
            p("y", Kind::Length, false, "New Y position; default keep it."),
        ] }),
        "pcb.outline.polygon" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("points", Kind::Points, true, "Corner points [x, y] in order round the board; at least three."),
            p("corner_radius", Kind::Length, false, "Corner radius; default 0 for sharp corners."),
        ] }),
        _ => None,
    }
}
