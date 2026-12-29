//! Parameter lists; see the parent module.

#[allow(unused_imports)]
use super::{Kind, Param, p};

pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
        "pcb.route.glossing.gloss_selected" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("net", Kind::Net, false, "Net name; unused for selected tracks."),
            p("items", Kind::Any, false, "List of track ids to smooth; default the selection."),
        ] }),
        "pcb.route.glossing.gloss_net" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("net", Kind::Net, false, "Net name to smooth; give it."),
            p("items", Kind::Any, false, "List of track ids; unused for a net."),
        ] }),
        "pcb.route.glossing.gloss_all" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("net", Kind::Net, false, "Net name; unused for all tracks."),
            p("items", Kind::Any, false, "List of track ids; unused for all tracks."),
        ] }),
        "pcb.route.retrace_selected" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("net", Kind::Net, false, "Net name; unused for retracing."),
            p("items", Kind::Any, false, "List of track ids to retrace; default the selection."),
        ] }),
        "pcb.route.remove_loops" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("net", Kind::Net, false, "Net name to tidy; default every net."),
            p("items", Kind::Any, false, "List of object ids; unused here."),
        ] }),
        "pcb.tools.update_footprint_from_library" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("designators", Kind::Any, false, "List of designators to update; default the selected parts."),
            p("part", Kind::Text, false, "Library part id to take the footprint from; default the part each component was chosen from."),
            p("placed", Kind::Any, false, "List of {board, designator} pairs; use instead of board and designators."),
            p("preview", Kind::Yes, false, "List what would change without applying it; default false."),
        ] }),
        "pcb.tools.update_from_pcb_libraries" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
        ] }),
        "pcb.tools.update_from_library" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("designators", Kind::Any, false, "List of designators to check; default every part on the board."),
            p("apply", Kind::Yes, false, "Reload the changed parts; default false."),
        ] }),
        "pcb.tools.reannotate.re_annotate" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("order", Kind::Choice(&["rows", "columns"]), false, "Order to number parts in; default \"rows\"."),
            p("band", Kind::Length, false, "Row spacing used to group parts; default 2.54mm."),
        ] }),
        "pcb.route.fanout.fan_out_component" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("component", Kind::Text, false, "Component designator; give it to fan out a component."),
            p("designators", Kind::Any, false, "List of designators; unused here."),
            p("net", Kind::Net, false, "Net name; unused here."),
            p("pad", Kind::Pin, false, "Pad as \"U1.3\"; unused here."),
            p("nets", Kind::Any, false, "List of net names to limit it to; default all."),
            p("layer", Kind::Layer, false, "Layer for the vias to lead to; default the other side."),
            p("at", Kind::Point, false, "Point [x, y]; unused here."),
        ] }),
        "pcb.route.fanout.fan_out_selected_components" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("component", Kind::Text, false, "Component designator; unused here."),
            p("designators", Kind::Any, false, "List of designators to fan out; default the selected parts."),
            p("net", Kind::Net, false, "Net name; unused here."),
            p("pad", Kind::Pin, false, "Pad as \"U1.3\"; unused here."),
            p("nets", Kind::Any, false, "List of net names to limit it to; default all."),
            p("layer", Kind::Layer, false, "Layer for the vias to lead to; default the other side."),
            p("at", Kind::Point, false, "Point [x, y]; unused here."),
        ] }),
        "pcb.route.fanout.fan_out_net" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("component", Kind::Text, false, "Component designator; unused here."),
            p("designators", Kind::Any, false, "List of designators; unused here."),
            p("net", Kind::Net, false, "Net name to fan out; give it."),
            p("pad", Kind::Pin, false, "Pad as \"U1.3\"; unused here."),
            p("nets", Kind::Any, false, "List of net names; unused here."),
            p("layer", Kind::Layer, false, "Layer for the vias to lead to; default the other side."),
            p("at", Kind::Point, false, "Point [x, y]; unused here."),
        ] }),
        "pcb.route.fanout.fan_out_pad" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("component", Kind::Text, false, "Component designator; unused here."),
            p("designators", Kind::Any, false, "List of designators; unused here."),
            p("net", Kind::Net, false, "Net name; unused here."),
            p("pad", Kind::Pin, false, "Pad as \"U1.3\"; give it to fan out that pad."),
            p("nets", Kind::Any, false, "List of net names to limit it to; default all."),
            p("layer", Kind::Layer, false, "Layer for the vias to lead to; default the other side."),
            p("at", Kind::Point, false, "Point [x, y]; unused here."),
        ] }),
        "pcb.route.fanout.fan_out_connection" => Some(const { &[
            p("board", Kind::Whole, false, "Board index; default 0."),
            p("component", Kind::Text, false, "Component designator; unused here."),
            p("designators", Kind::Any, false, "List of designators; unused here."),
            p("net", Kind::Net, false, "Net name; unused here."),
            p("pad", Kind::Pin, false, "Pad as \"U1.3\"; give it instead of a point."),
            p("nets", Kind::Any, false, "List of net names to limit it to; default all."),
            p("layer", Kind::Layer, false, "Layer for the vias to lead to; default the other side."),
            p("at", Kind::Point, false, "Point [x, y] near the connection; give it instead of a pad."),
        ] }),
        _ => None,
    }
}
