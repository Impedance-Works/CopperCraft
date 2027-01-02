//! Which format number a document is saved with.
//!
//! Reading skips a key it does not know, so an older version that opens a file with a new one
//! drops it on the next save and says nothing. It does refuse a number above its own. So a
//! document holding something the last release would drop gets a higher number, and any other
//! keeps the old one, which the release still opens.
//!
//! A new field on a saved type belongs here: add it to the newest number while no release writes
//! that, and to a new number after.

use super::{BOARD_FORMAT, PROJECT_FORMAT, SHEET_FORMAT};
use crate::dimension::DimUnit;
use crate::{Project, pcb, sch};

/// `ccprj 2`: the font new text starts with.
///
/// `ccprj 3`: the KiCad files it came from, and which of its 3D models are theirs.
///
/// `ccprj 4`: what an imported board calls the nets that CopperCraft names otherwise, and a variant
/// that keeps parts out of the bill of materials or the position files, or off the board. Older
/// versions refuse those lines anyway; the number makes them say that a newer version is needed.
pub(super) fn of_project(p: &Project) -> &'static str {
    if !p.net_names.is_empty() || p.variants.iter().any(|v| !v.not_in_bom.is_empty() || !v.not_in_pos_files.is_empty() || !v.not_on_board.is_empty()) {
        return PROJECT_FORMAT;
    }
    if p.kicad.is_some() || p.models.iter().any(|m| m.kicad.is_some()) {
        return "ccprj 3";
    }
    if p.font.is_default() { "ccprj 1" } else { "ccprj 2" }
}

/// `ccsch 2`: a symbol whose other display modes have their own pins, and the
/// types of a parameter set's parameters.
///
/// `ccsch 3`: from KiCad, the names of a part in each channel of a repeated sheet, "unconnected"
/// pins, and the library name of a pin set to another function. Without them the nets change. Also the fonts of [`for_fonts`].
///
/// `ccsch 4`: a signal harness with a line width of its own, arrow-ended lines, and fonts stored for shown part texts and pins.
pub(super) fn of_sheet(s: &sch::Sheet) -> &'static str {
    let fonted = s.items.iter().any(|i| match &i.kind {
        sch::Kind::Component(c) => c.shown.iter().flatten().any(|t| t.font.is_some()) || c.symbol.pins.iter().any(|p| p.number_font.is_some() || p.name_font.is_some()),
        _ => false,
    });
    let is_arrow = |s: &sch::Shape| matches!(s, sch::Shape::ArrowLine { .. });
    let arrow = s.items.iter().any(|i| match &i.kind {
        sch::Kind::Shape(s) => is_arrow(s),
        sch::Kind::Component(c) => c.symbol.shapes.iter().any(is_arrow),
        _ => false,
    });
    if fonted || arrow {
        return SHEET_FORMAT;
    }
    let newest = |c: &sch::Component| !c.attrs.channels.is_empty() || c.symbol.pins.iter().any(|p| p.no_connect || p.own_name.is_some());
    if s.items.iter().any(|i| matches!(&i.kind, sch::Kind::SignalHarness { width: Some(_), .. })) {
        return SHEET_FORMAT;
    }
    if s.items.iter().any(|i| matches!(&i.kind, sch::Kind::Component(c) if newest(c))) {
        return "ccsch 3";
    }
    let newer = s.items.iter().any(|i| match &i.kind {
        sch::Kind::Component(c) => c.symbol.modes.is_some(),
        sch::Kind::ParameterSet(p) => !p.types.is_empty(),
        _ => false,
    });
    if newer { "ccsch 2" } else { "ccsch 1" }
}

/// `ccpcb 2`: solder mask on pads and vias, the chosen stackup, Altium's layer numbers, hidden
/// layers, accepted violations, pad and polygon classes, mechanical layer pairs, what a keepout keeps out,
/// what an import could not hold, and the scale and path of a 3D model.
///
/// `ccpcb 3`: a polygon's smallest piece of copper, and dead copper taken out of one without a net.
///
/// `ccpcb 4`: tracks with settings of their own in the Altium file, how a via is closed up (IPC-4761), in a footprint too, and the fonts of [`for_fonts`].
///
/// `ccpcb 5`: length tuning patterns.
///
/// `ccpcb 6`: a dimension in centimetres, board text with a width of its own, locked tracks,
/// arcs, vias, fills and pours, or silkscreen not cut at solder mask openings, as a KiCad board's
/// plot settings can say.
pub(super) fn of_board(b: &pcb::Board) -> &'static str {
    let new = |i: &pcb::Item| match &i.kind {
        pcb::Kind::Dimension(d) => d.unit == DimUnit::Cm,
        pcb::Kind::Text(t) => t.width.is_some(),
        _ => false,
    };
    // An older version would drop whose keepout an entry is, and give it to every one with its id.
    let of_a_part = b.keepout_kinds.iter().any(|k| matches!(k.owner, pcb::KeepOutOwner::Component(_)));
    if b.silk_over_mask || of_a_part || !b.live_locks().is_empty() || b.items.iter().chain(&b.shelved).any(|i| new(i)) || b.components.iter().any(|c| c.footprint.items.iter().any(new)) {
        return BOARD_FORMAT;
    }
    if !b.tunings.is_empty() {
        return "ccpcb 5";
    }
    let closed = |i: &pcb::Item| matches!(&i.kind, pcb::Kind::Via(v) if v.mask.protection.is_some());
    if !b.own_settings.is_empty() || b.items.iter().chain(&b.shelved).any(|i| closed(i)) || b.components.iter().any(|c| c.footprint.items.iter().any(closed)) {
        return "ccpcb 4";
    }
    let item = |i: &pcb::Item| match &i.kind {
        pcb::Kind::Pad(p) => !p.expansion.tented.is_none(),
        pcb::Kind::Via(v) => !v.mask.is_tented(),
        _ => false,
    };
    let pour = |i: &pcb::Item| matches!(&i.kind, pcb::Kind::Pour(p) if p.settings.min_island.is_some() || p.settings.remove_dead);
    if b.items.iter().chain(&b.shelved).any(|i| pour(i)) {
        return "ccpcb 3";
    }
    let body = |x: &pcb::Body| !x.file.is_empty() || x.placement.as_ref().is_some_and(|p| p.scaled());
    let newer = b.stackup.is_some()
        || !b.pad_classes.is_empty()
        || !b.polygon_classes.is_empty()
        || !b.layer_pairs.is_empty()
        || !b.keepout_kinds.is_empty()
        || !b.not_held.is_empty()
        || b.options.as_ref().is_some_and(|o| !o.hidden_layers.is_empty() || !o.waivers.is_empty())
        || b.stack.layers.iter().any(|l| l.altium.is_some())
        || b.items.iter().chain(&b.shelved).any(|i| item(i))
        || b.components.iter().any(|c| c.footprint.items.iter().any(item) || c.footprint.bodies.iter().any(body));
    if newer { "ccpcb 2" } else { "ccpcb 1" }
}

/// The finished `doc`, with the number `newest` when a text in it is in a font 0.2.1 lacks: that
/// version would draw it in Inter, on the board too. A text field saying the same has its quotes
/// escaped, so it does not count.
pub(super) fn for_fonts(mut doc: String, newest: &str) -> String {
    let newer = &pcb::FONT_FAMILIES[pcb::FIRST_FAMILIES..];
    let used = doc.match_indices(FAMILY).any(|(i, _)| {
        let rest = &doc[i + FAMILY.len()..];
        newer.iter().any(|f| rest.get(..f.len()).is_some_and(|s| s.eq_ignore_ascii_case(f)) && rest[f.len()..].starts_with('"'))
    });
    if used && let Some(rest) = doc.strip_prefix("{\"format\":\"") && let Some(end) = rest.find('"') {
        doc = format!("{{\"format\":\"{newest}{}", &rest[end..]);
    }
    doc
}

const FAMILY: &str = "\"family\":\"";
