//! Parameter lists; see the parent module.

#[allow(unused_imports)]
use super::{Kind, Param, p};

pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
        "pcb.place.drawing_line" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("layer", Kind::Layer, true, "Layer by name or number, such as \"mechanical1\" or 0."),
            p("points", Kind::Points, true, "Line corners [x, y]; at least two."),
            p("width", Kind::Length, false, "Line width; default 0.25mm."),
        ] }),
        "pcb.place.rectangle" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("layer", Kind::Layer, true, "Layer by name or number, such as \"mechanical1\" or 0."),
            p("a", Kind::Point, true, "First corner [x, y]."),
            p("b", Kind::Point, true, "Opposite corner [x, y]."),
            p("width", Kind::Length, false, "Line width; default 0.25mm."),
        ] }),
        "pcb.place.region" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("points", Kind::Points, true, "Region corners [x, y]; at least three."),
            p("kind", Kind::Choice(&["copper", "pour_cutout", "board_cutout", "keepout"]), false, "Region kind; default copper."),
            p("layer", Kind::Layer, false, "Layer; default top copper, \"all\" for a keepout, or the board's layers for a board cutout."),
            p("net", Kind::Net, false, "Net name on copper; default no net."),
        ] }),
        "pcb.place.keepout_track" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("points", Kind::Points, true, "Line corners [x, y]; at least two."),
            p("width", Kind::Length, false, "Line width; default 0.25mm."),
            p("layer", Kind::Layer, false, "Copper layer, or \"all\" for every layer; default \"all\"."),
        ] }),
        "pcb.place.drill_table" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("at", Kind::Point, false, "Top left corner [x, y]; default right of the board."),
            p("layer", Kind::Layer, false, "Non-copper layer; default \"mechanical1\"."),
            p("text_height", Kind::Length, false, "Text height, at least 0.2mm; default 1mm."),
        ] }),
        "pcb.place.layer_stack_table" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("at", Kind::Point, false, "Top left corner [x, y]; default right of the board, under any other table."),
            p("layer", Kind::Layer, false, "Non-copper layer; default \"mechanical1\"."),
            p("text_height", Kind::Length, false, "Text height, at least 0.2mm; default 1mm."),
        ] }),
        "pcb.place.hole" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("at", Kind::Point, true, "Hole center [x, y]."),
            p("diameter", Kind::Length, true, "Hole diameter, at least 0.2mm."),
            p("plated", Kind::Yes, false, "Make the hole plated with a copper pad; default false."),
            p("pad", Kind::Length, false, "Pad diameter; default 1mm wider than the hole when plated, else the hole size."),
            p("net", Kind::Net, false, "Net name; default no net."),
        ] }),
        "pcb.place.text" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("at", Kind::Point, true, "Lower left corner [x, y] as seen from the top."),
            p("text", Kind::Text, true, "Text to place."),
            p("layer", Kind::Layer, false, "Layer by name or number; default \"top_silk\"."),
            p("height", Kind::Length, false, "Text height, at least 0.5mm; default 1mm."),
            p("stroke", Kind::Length, false, "Stroke width; default 15% of the height."),
            p("rotation", Kind::Angle, false, "Rotation in degrees counter-clockwise; default 0."),
            p("mirror", Kind::Yes, false, "Mirror the text; default true on bottom layers."),
            p("font", Kind::Text, false, "\"stroke\" or a bundled TrueType family; default the board's text font."),
            p("bold", Kind::Yes, false, "Bold TrueType text; default the board font's setting."),
            p("italic", Kind::Yes, false, "Italic TrueType text; default the board font's setting."),
        ] }),
        "pcb.place.fill" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("layer", Kind::Layer, false, "Layer by name or number; default top copper (0)."),
            p("a", Kind::Point, true, "First corner [x, y]."),
            p("b", Kind::Point, true, "Opposite corner [x, y]."),
            p("net", Kind::Net, false, "Net name on copper; default no net."),
        ] }),
        "pcb.place.keepout" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("a", Kind::Point, false, "First corner [x, y] of a rectangle; give with b, or give points instead."),
            p("b", Kind::Point, false, "Opposite corner [x, y] of a rectangle; give with a, or give points instead."),
            p("points", Kind::Points, false, "Polygon corners [x, y]; at least three, instead of a and b; default none."),
            p("layer", Kind::Layer, false, "Copper layer, or \"all\" for every layer; default \"all\"."),
        ] }),
        _ => None,
    }
}
