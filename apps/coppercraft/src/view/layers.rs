//! Layer names, colors and order, and which side of the board an item is seen on.

use super::*;

/// The colour layer `l` is drawn in: the user's (Preferences > Layer Colors), else the colour set's.
pub fn layer_color(l: pcb::Layer, copper: usize) -> Color32 {
    crate::shell::prefs::layer_color(|| layer_name(l, copper)).map_or_else(|| palette().layer(l, copper), rgb)
}

/// Altium's default name for a layer on a board with `copper` copper layers.
pub fn layer_name(l: pcb::Layer, copper: usize) -> String {
    use pcb::Layer::*;
    match l {
        Copper(0) => "Top Layer".into(),
        Copper(n) if n as usize + 1 >= copper => "Bottom Layer".into(),
        Copper(n) => format!("Mid-Layer {n}"),
        Plane(n) => format!("Internal Plane {}", n + 1),
        Mechanical(n) => format!("Mechanical {n}"),
        TopOverlay => "Top Overlay".into(),
        BottomOverlay => "Bottom Overlay".into(),
        TopPaste => "Top Paste".into(),
        BottomPaste => "Bottom Paste".into(),
        TopSolder => "Top Solder".into(),
        BottomSolder => "Bottom Solder".into(),
        KeepOut => "Keep-Out Layer".into(),
        DrillGuide => "Drill Guide".into(),
        DrillDrawing => "Drill Drawing".into(),
        MultiLayer => "Multi-Layer".into(),
    }
}

/// The board's layer tabs in Altium's order with their names: copper and planes in stack order
/// (named as in the stack), Mechanical 1 and every other mechanical layer in `used`, then the
/// overlays, paste, solder, drill guide, keep-out, drill drawing and multi-layer.
pub fn board_layers(b: &pcb::Board, used: &[pcb::Layer]) -> Vec<(pcb::Layer, String)> {
    use pcb::Layer::*;
    let copper = b.stack.copper_count().max(2);
    let mut out: Vec<(pcb::Layer, String)> = b
        .stack
        .layers
        .iter()
        .filter_map(|s| s.layer.filter(|l| matches!(l, Copper(_) | Plane(_))).map(|l| (l, if s.name.trim().is_empty() { layer_name(l, copper) } else { s.name.trim().to_string() })))
        .collect();
    if out.is_empty() {
        out = [Copper(0), Copper(1)].map(|l| (l, layer_name(l, 2))).into();
    }
    let mut mech: Vec<u8> = used.iter().filter_map(|l| if let Mechanical(n) = l { Some(*n) } else { None }).chain([1]).collect();
    mech.sort_unstable();
    mech.dedup();
    out.extend(mech.into_iter().map(|n| (Mechanical(n), layer_name(Mechanical(n), copper))));
    out.extend([TopOverlay, BottomOverlay, TopPaste, BottomPaste, TopSolder, BottomSolder, DrillGuide, KeepOut, DrillDrawing, MultiLayer].map(|l| (l, layer_name(l, copper))));
    out
}

/// The side of `b` layer `active` is on: true for the bottom, `None` for neither.
pub fn board_side(b: &pcb::Board, active: Option<pcb::Layer>) -> Option<bool> {
    use pcb::Layer::{Copper, TopOverlay, TopPaste, TopSolder};
    match active? {
        Copper(0) | TopOverlay | TopPaste | TopSolder => Some(false),
        Copper(n) if n >= b.stack.copper_count().max(2) as u8 - 1 => Some(true),
        l => bottom_side(l).then_some(true),
    }
}

/// [`placed_kind`] as it is seen on the board: a flipped part's pads have their top copper at the
/// bottom. What a part's own pad says of itself stays as its footprint has it.
pub fn seen_kind(c: &pcb::Component, k: &pcb::Kind, flip: Flip, special: bool) -> pcb::Kind {
    let mut k = placed_kind(c, k, flip, special);
    if let pcb::Kind::Pad(pad) = &mut k && c.placement.mirror {
        pad.swap_sides();
    }
    k
}

/// A primitive of a placed part's footprint in board space, on the layer it lands on.
pub fn placed_kind(c: &pcb::Component, k: &pcb::Kind, flip: Flip, special: bool) -> pcb::Kind {
    let mut out = coppercraft_render::placed_kind(c, k, flip);
    if let (pcb::Kind::Text(t), pcb::Kind::Text(own)) = (&mut out, k) {
        if special {
            t.text = part_text::special(c, &own.text);
        } else {
            t.text.clone_from(&own.text);
        }
    }
    out
}

pub(super) fn bottom_side(l: pcb::Layer) -> bool {
    matches!(l, pcb::Layer::BottomOverlay | pcb::Layer::BottomPaste | pcb::Layer::BottomSolder | pcb::Layer::BOTTOM_COURTYARD)
}

/// The outer side whose copper `l` is, among `layers`: true for the bottom.
pub(super) fn outer_copper(l: pcb::Layer, layers: &[pcb::Layer]) -> Option<bool> {
    let last = layers.iter().filter_map(|l| if let pcb::Layer::Copper(n) = l { Some(*n) } else { None }).max();
    if let pcb::Layer::Copper(n) = l { if n == 0 { Some(false) } else { (Some(n) == last).then_some(true) } } else { None }
}

/// Paint order: bottom side, then the copper and internal planes as the stack has them (`order` lists
/// those top to bottom), then masks, silk and the rest. The active layer goes over all of
/// them, with only pads and vias over it, and from top or bottom copper the silk of that side:
/// copper is drawn see-through, so silk under it would turn orange and be hard to read.
pub(super) fn paint_order(mut order: Vec<pcb::Layer>, active: pcb::Layer) -> Vec<pcb::Layer> {
    let silk = outer_copper(active, &order).map(|bottom| if bottom { pcb::Layer::BottomOverlay } else { pcb::Layer::TopOverlay });
    let copper: Vec<_> = order.iter().copied().filter(|l| matches!(l, pcb::Layer::Copper(_) | pcb::Layer::Plane(_))).collect();
    order.sort_by_key(|l| match l {
        pcb::Layer::MultiLayer => 31,
        _ if *l == active => 30,
        _ if Some(*l) == silk => 32,
        _ if bottom_side(*l) => i32::MIN,
        pcb::Layer::Copper(_) | pcb::Layer::Plane(_) => -(copper.iter().position(|c| c == l).unwrap_or(0) as i32),
        pcb::Layer::TopSolder | pcb::Layer::TopPaste => 21,
        pcb::Layer::TopOverlay => 22,
        _ => 23,
    });
    order
}
