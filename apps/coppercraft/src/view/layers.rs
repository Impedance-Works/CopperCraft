//! Layer names, colors and order, and which side of the board an item is seen on.

use super::*;

/// The colour layer `l` is drawn in: the user's (Preferences > Layer Colors), else the default.
pub fn layer_color(l: pcb::Layer, copper: usize) -> Color32 {
    if crate::shell::prefs::layer_colors_changed()
        && let Some(c) = crate::shell::prefs::layer_color(&layer_name(l, copper))
    {
        return rgb(c);
    }
    default_layer_color(l, copper)
}

/// Altium's default layer colours. Copper `n` between top and bottom is Mid-Layer `n`.
pub fn default_layer_color(l: pcb::Layer, copper: usize) -> Color32 {
    use pcb::Layer::*;
    const MID: [u32; 8] = [0xBC8E00, 0x70DBFA, 0x00CC66, 0x9966FF, 0x00FFFF, 0x800080, 0xFF00FF, 0x808000];
    const PLANE: [u32; 4] = [0x008000, 0x800000, 0x808000, 0x008080];
    const MECH: [u32; 16] = [
        0xFF00FF, 0x800080, 0x008000, 0x808000, 0xFF6600, 0x0080FF, 0x00FF80, 0xFFAAFF, 0xB0B000, 0x80FFFF, 0x6699FF, 0xFF9999, 0xCC66FF, 0x99FF66, 0x00CCCC, 0xFFCC66,
    ];
    let pick = |t: &[u32], n: u8| rgb(t[(n.max(1) as usize - 1) % t.len()]);
    match l {
        Copper(0) => rgb(0xFF0000),
        Copper(n) if n as usize + 1 >= copper => rgb(0x0000FF),
        Copper(n) => pick(&MID, n),
        Plane(n) => pick(&PLANE, n + 1),
        Mechanical(n) => pick(&MECH, n),
        TopOverlay => rgb(0xFFFF00),
        BottomOverlay => rgb(0x808000),
        TopPaste => rgb(0x808080),
        BottomPaste => rgb(0x800000),
        TopSolder => rgb(0x800080),
        BottomSolder => rgb(0xFF00FF),
        KeepOut => rgb(0xFF00FF),
        DrillGuide => rgb(0x800000),
        DrillDrawing => rgb(0xFF002A),
        MultiLayer => rgb(0xC0C0C0),
    }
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
    let pl = c.placement.xf();
    let mut k = k.clone();
    let side = |l: pcb::Layer| if pl.mirror { l.other_side(flip) } else { l };
    match &mut k {
        pcb::Kind::Track { layer, a, b, .. } => (*layer, *a, *b) = (side(*layer), pl.apply(*a), pl.apply(*b)),
        pcb::Kind::Arc { layer, arc, .. } => {
            *layer = side(*layer);
            let s = pl.apply(arc.start_point());
            arc.centre = pl.apply(arc.centre);
            arc.start = ((s.y - arc.centre.y) as f64).atan2((s.x - arc.centre.x) as f64).to_degrees();
            if pl.mirror {
                arc.sweep = -arc.sweep;
            }
        }
        pcb::Kind::Pad(pad) => {
            pad.layer = side(pad.layer);
            pad.at = pl.apply(pad.at);
            pad.angle = pl.angle(pad.angle);
        }
        pcb::Kind::Via(v) => v.at = pl.apply(v.at),
        pcb::Kind::Text(t) => {
            *t = pcb::Text { layer: side(t.layer), ..coppercraft_gerber::font::placed_text(t, &pl) };
            if special {
                t.text = part_text::special(c, &t.text);
            }
        }
        pcb::Kind::Region { layer, polygon, .. } => {
            *layer = side(*layer);
            polygon.outline.iter_mut().chain(polygon.holes.iter_mut().flatten()).for_each(|q| *q = pl.apply(*q));
        }
        pcb::Kind::Fill { layer, a, b, angle } => {
            *layer = side(*layer);
            shape::place_fill(a, b, angle, &pl);
        }
        pcb::Kind::Pour(_) => {}
        pcb::Kind::Dimension(d) => {
            d.layer = side(d.layer);
            d.transform(&pl);
        }
    }
    k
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
