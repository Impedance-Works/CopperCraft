//! Board furniture: free-form outlines, mounting holes, text, copper fills and keepouts.

use super::nettools::layer_words;
use super::{Len, P, board_mut};
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::geom::{Arc, Coord, Point, Polygon, Rect, mm, pt};
use coppercraft_model::{Id, copper, part_text, pcb};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_OUTLINE_POLYGON, &PCB_PLACE_HOLE, &PCB_PLACE_TEXT, &PCB_SET_TEXT, &PCB_TEXT_MOVE, &PCB_PLACE_FILL, &PCB_PLACE_KEEPOUT]
}

/// A layer by name or copper number: `0`/"top", "bottom", "top_silk", "bottom_silk", "keepout", or a
/// copper layer by its name in the stack ("GND").
#[derive(Deserialize, Clone)]
#[serde(untagged)]
pub(crate) enum LayerArg {
    N(u8),
    S(String),
}

pub(crate) fn layer(b: &pcb::Board, l: &LayerArg) -> Result<pcb::Layer> {
    let last = b.stack.copper_count().max(2) as u8 - 1;
    let plain = |s: &str| s.to_ascii_lowercase().replace([' ', '_', '-', '.'], "");
    let s = match l {
        LayerArg::N(n) if *n <= last => return Ok(copper::named(&copper::layers(b), pcb::Layer::Copper(*n))),
        LayerArg::N(n) => return Err(Error::Refused(format!("the board has no copper layer {n} (0 is top, {last} is bottom)"))),
        LayerArg::S(s) => plain(s),
    };
    Ok(match s.as_str() {
        "top" | "toplayer" | "fcu" | "topcopper" => pcb::Layer::Copper(0),
        "bottom" | "bottomlayer" | "bcu" | "bottomcopper" => pcb::Layer::Copper(last),
        "topsilk" | "topoverlay" | "silk" | "fsilks" | "topsilkscreen" | "toplegend" => pcb::Layer::TopOverlay,
        "bottomsilk" | "bottomoverlay" | "bsilks" | "bottomsilkscreen" | "bottomlegend" => pcb::Layer::BottomOverlay,
        "keepout" | "all" => pcb::Layer::KeepOut,
        "toppaste" => pcb::Layer::TopPaste,
        "bottompaste" => pcb::Layer::BottomPaste,
        "topsolder" | "topmask" | "topsoldermask" => pcb::Layer::TopSolder,
        "bottomsolder" | "bottommask" | "bottomsoldermask" => pcb::Layer::BottomSolder,
        "drillguide" => pcb::Layer::DrillGuide,
        "drilldrawing" => pcb::Layer::DrillDrawing,
        "multilayer" => pcb::Layer::MultiLayer,
        n if n.strip_prefix("mechanical").or_else(|| n.strip_prefix("mech")).is_some_and(|k| k.parse::<u8>().is_ok_and(|k| (1..=32).contains(&k))) => {
            pcb::Layer::Mechanical(n.trim_start_matches(|c: char| c.is_ascii_alphabetic()).parse().unwrap_or(1))
        }
        n => match n.parse::<u8>() {
            Ok(k) => return layer(b, &LayerArg::N(k)),
            Err(_) => return b.stack.layers.iter().filter(|x| plain(&x.name) == n).find_map(|x| x.layer.filter(|l| l.is_copper())).ok_or_else(|| Error::Refused(format!("`{n}` is not a layer (use top, bottom, a copper number or its name in the layer stack, top_silk, bottom_silk, top_paste, bottom_paste, top_solder, bottom_solder, mechanical1 to mechanical32, keepout or multilayer)"))),
        },
    })
}

/// A copper layer by number or name.
pub(crate) fn copper_layer(b: &pcb::Board, l: &LayerArg) -> Result<pcb::Layer> {
    let found = layer(b, l)?;
    copper::position(&copper::layers(b), found).map(|_| found).ok_or_else(|| Error::Refused(format!("{} is not a copper layer (use top, bottom, a number from 0 at the top, or its name in the layer stack)", layer_words(b, found))))
}

pub(crate) fn net_id(b: &mut pcb::Board, name: Option<String>) -> Option<pcb::NetId> {
    let name = name?;
    Some(b.net(&name).unwrap_or_else(|| {
        b.nets.push(pcb::Net { name });
        pcb::NetId(b.nets.len() as u32 - 1)
    }))
}

pub(crate) fn push(s: &mut Session, board: usize, net: Option<String>, mut kind: pcb::Kind) -> Result<Value> {
    let id = s.project.new_id();
    let b = board_mut(s, board)?;
    let net = net_id(b, net);
    if let pcb::Kind::Pad(p) = &mut kind {
        p.net = net;
    }
    b.items.push(pcb::Item { id, origin: None, net, kind }.into());
    Ok(json!({"id": id.0}))
}

// ---- outline

/// Whether segments ab and cd cross or touch (collinear overlaps included).
pub(crate) fn segments_meet(a: Point, b: Point, c: Point, d: Point) -> bool {
    let side = |p: Point, q: Point, r: Point| (q - p).cross(r - p).signum();
    let on = |p: Point, q: Point, r: Point| r.x >= p.x.min(q.x) && r.x <= p.x.max(q.x) && r.y >= p.y.min(q.y) && r.y <= p.y.max(q.y);
    let (d1, d2, d3, d4) = (side(c, d, a), side(c, d, b), side(a, b, c), side(a, b, d));
    if d1 * d2 < 0 && d3 * d4 < 0 {
        return true;
    }
    (d1 == 0 && on(c, d, a)) || (d2 == 0 && on(c, d, b)) || (d3 == 0 && on(a, b, c)) || (d4 == 0 && on(a, b, d))
}

/// The first pair of non-neighbouring sides that cross, as side indices.
pub(crate) fn self_intersection(pts: &[Point]) -> Option<(usize, usize)> {
    let n = pts.len();
    for i in 0..n {
        for j in i + 1..n {
            if j == i + 1 || (i == 0 && j == n - 1) {
                continue;
            }
            if segments_meet(pts[i], pts[(i + 1) % n], pts[j], pts[(j + 1) % n]) {
                return Some((i, j));
            }
        }
    }
    None
}

/// Closed outline edges through `pts`, each corner rounded to `r` (0 for sharp corners).
pub(crate) fn rounded_outline(pts: &[Point], r: Coord) -> Result<Vec<pcb::Edge>> {
    let n = pts.len();
    // For each corner: where the side coming in ends, where the side going out starts, the arc.
    let mut corners: Vec<(Point, Point, Option<Arc>)> = vec![];
    for i in 0..n {
        let (prev, v, next) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
        let (u, w) = (prev - v, next - v);
        let (lu, lw) = (u.length(), w.length());
        let cross = u.cross(w);
        if r == 0 || cross == 0 {
            corners.push((v, v, None));
            continue;
        }
        let (ux, uy, wx, wy) = (u.x as f64 / lu, u.y as f64 / lu, w.x as f64 / lw, w.y as f64 / lw);
        let half = ((ux * wx + uy * wy).clamp(-1.0, 1.0).acos()) / 2.0;
        let t = r as f64 / half.tan();
        if t > lu / 2.0 + 1.0 || t > lw / 2.0 + 1.0 {
            return Err(Error::Refused(format!("corner {} at ({:.3} mm, {:.3} mm) is too sharp or its sides too short for a {:.3} mm radius (use a smaller corner_radius)", i + 1, coppercraft_model::geom::to_mm(v.x), coppercraft_model::geom::to_mm(v.y), coppercraft_model::geom::to_mm(r))));
        }
        let (bx, by) = (ux + wx, uy + wy);
        let bl = (bx * bx + by * by).sqrt();
        let dist = r as f64 / half.sin();
        let c = v + pt((bx / bl * dist).round() as Coord, (by / bl * dist).round() as Coord);
        let t1 = v + pt((ux * t).round() as Coord, (uy * t).round() as Coord);
        let t2 = v + pt((wx * t).round() as Coord, (wy * t).round() as Coord);
        let ang = |p: Point| ((p.y - c.y) as f64).atan2((p.x - c.x) as f64).to_degrees();
        let start = ang(t1);
        let sweep = (ang(t2) - start + 540.0).rem_euclid(360.0) - 180.0;
        corners.push((t1, t2, Some(Arc { centre: c, radius: r, start: start.rem_euclid(360.0), sweep })));
    }
    let mut out = vec![];
    for i in 0..n {
        let (from, to) = (corners[i].1, corners[(i + 1) % n].0);
        if from != to {
            out.push(pcb::Edge::Line { a: from, b: to });
        }
        if let Some(arc) = corners[(i + 1) % n].2 {
            out.push(pcb::Edge::Arc { arc });
        }
    }
    Ok(out)
}

cmd!(PCB_OUTLINE_POLYGON, "pcb.outline.polygon", "Board Shape: Polygon", "Make the board outline the closed polygon through `points` (at least three corners, sides must not cross), with optional rounded corners.", edits: true,
    example: json!({"board": 0, "points": [[0, 0], ["40mm", 0], ["40mm", "20mm"], ["20mm", "30mm"], [0, "20mm"]], "corner_radius": "1mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, points: Vec<P>, corner_radius: Option<Len> }
        let a: A = params("pcb.outline.polygon", v)?;
        let mut pts: Vec<Point> = a.points.iter().map(|p| p.pt()).collect();
        pts.dedup();
        if pts.len() > 1 && pts.first() == pts.last() {
            pts.pop();
        }
        if pts.len() < 3 {
            return Err(Error::Refused(format!("a board outline needs at least three different corners, got {}", pts.len())));
        }
        if let Some((i, j)) = self_intersection(&pts) {
            return Err(Error::Refused(format!("side {} (points {} to {}) crosses side {} (points {} to {}): reorder the points so the outline goes once around the board", i + 1, i + 1, (i + 1) % pts.len() + 1, j + 1, j + 1, (j + 1) % pts.len() + 1)));
        }
        if coppercraft_model::geom::ring_area(&pts).abs() < 1.0 {
            return Err(Error::Refused("those points are all on one line: the outline has no area".into()));
        }
        let r = a.corner_radius.map_or(0, |l| l.0);
        if r < 0 {
            return Err(Error::Refused("corner_radius cannot be negative".into()));
        }
        let edges = rounded_outline(&pts, r)?;
        let n = edges.len();
        board_mut(s, a.board)?.outline = edges;
        Ok(json!({"edges": n}))
    });

// ---- holes

cmd!(PCB_PLACE_HOLE, "pcb.place.hole", "Mounting Hole", "Place a mounting hole. It is non-plated (no copper, in the NPTH drill file) unless `plated` is true; a plated hole gets a round copper `pad` (default 1 mm wider than the hole) and may sit on a `net` such as GND. DRC keeps copper and the board edge clear of it.", edits: true,
    example: json!({"board": 0, "at": ["3.5mm", "3.5mm"], "diameter": "3.2mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, at: P, diameter: Len, #[serde(default)] plated: bool, pad: Option<Len>, net: Option<String> }
        let a: A = params("pcb.place.hole", v)?;
        let d = a.diameter.0;
        if d < mm(0.2) {
            return Err(Error::Refused("a hole must be at least 0.2 mm across (an M3 screw wants 3.2mm)".into()));
        }
        let pad = match (a.plated, a.pad) {
            (_, Some(p)) if p.0 < d => return Err(Error::Refused(format!("the pad ({} mm) must be at least as wide as the hole ({} mm)", coppercraft_model::geom::to_mm(p.0), coppercraft_model::geom::to_mm(d)))),
            (_, Some(p)) => p.0,
            (true, None) => d + mm(1.0),
            (false, None) => d,
        };
        if !a.plated && a.net.is_some() && pad <= d {
            return Err(Error::Refused("a non-plated hole with no pad has no copper to put on a net (set plated: true)".into()));
        }
        let kind = pcb::Kind::Pad(pcb::Pad {
            name: "MH".into(), at: a.at.pt(), angle: 0.0, layer: pcb::Layer::MultiLayer, shape: pcb::PadShape::Round, size: pt(pad, pad),
            bottom: None, mid: None, expansion: Default::default(), hole: Some(pcb::Hole { diameter: d, slot: None, plated: a.plated }), net: None,
        });
        push(s, a.board, a.net, kind)
    });

// ---- text

/// 15% of the height, and never under 0.15 mm (the thinnest line fabs promise to print).
pub(super) fn default_stroke(height: Coord) -> Coord {
    (height * 3 / 20).max(mm(0.15))
}

/// What a new board text is made of.
struct NewText {
    at: Point,
    text: String,
    height: Coord,
    width: Option<Coord>,
    stroke: Coord,
    layer: pcb::Layer,
    rotation: f64,
    mirror: bool,
    font: pcb::TextFont,
}

/// A new board text: mirrored text grows left from its anchor, so its anchor moves by the text's
/// width to keep `at` the lower left corner as seen from the top; a width equal to the height is
/// left out.
fn text_item(values: &coppercraft_model::frame::Fields, t: NewText) -> pcb::Text {
    let angle = t.rotation.rem_euclid(360.0);
    let glyph = t.width.unwrap_or(t.height);
    let measured = text_width(&values.fill_board(&values.fill_dots(&t.text, false)), &t.font, t.height, glyph);
    let at = if t.mirror { t.at + pt(measured, 0).rotated(angle) } else { t.at };
    pcb::Text { layer: t.layer, at, text: t.text, height: t.height, width: t.width.filter(|w| *w != t.height), stroke: t.stroke, angle, mirror: t.mirror, font: t.font, text_box: None, on_baseline: false }
}

/// The text `pcb.place.text` places for `text` on `layer` at `at`, with the default stroke and the
/// board's default font. The app's String tool draws this item as its preview, so the preview and
/// the placed text are the same. None when `layer` takes no text (an internal plane, keepout or
/// multi-layer).
pub fn board_text_at(s: &Session, board: usize, at: Point, text: &str, height: Coord, layer: pcb::Layer, rotation: f64) -> Option<pcb::Text> {
    let b = s.project.boards.get(board)?;
    let below = text_side(b, layer).ok()?;
    let font = b.options.as_ref().map(|o| o.text_font.clone()).unwrap_or_default();
    let values = coppercraft_model::frame::Fields::of_board(&s.project, board);
    Some(text_item(&values, NewText { at, text: text.into(), height, width: None, stroke: default_stroke(height), layer, rotation, mirror: below, font }))
}

/// The font a text command asks for: `font` is `"stroke"` or a bundled TrueType family
/// (`coppercraft_gerber::ttf::FAMILIES`), and `bold` / `italic` style a TrueType font. What is left out
/// comes from `base` (the text's font now, or the board's default for new text).
pub(crate) fn font_arg(base: &pcb::TextFont, font: Option<&str>, bold: Option<bool>, italic: Option<bool>) -> Result<pcb::TextFont> {
    let families = coppercraft_gerber::ttf::FAMILIES.join(", ");
    let (family, b0, i0) = match (font.map(str::trim), base) {
        (Some(f), _) if f.eq_ignore_ascii_case("stroke") || f.eq_ignore_ascii_case(&pcb::TextFont::StrokeAltium.label("stroke")) => {
            if bold == Some(true) || italic == Some(true) {
                return Err(Error::Refused(format!("bold and italic are TrueType styles: give a TrueType font ({families})")));
            }
            return Ok(pcb::TextFont::from_label(f));
        }
        (Some(f), base) => {
            let family = coppercraft_gerber::ttf::FAMILIES.iter().find(|x| x.eq_ignore_ascii_case(f)).ok_or_else(|| Error::Refused(format!("no font `{f}`: use \"stroke\" or one of {families}")))?;
            let (b, i) = match base { pcb::TextFont::TrueType { bold, italic, .. } => (*bold, *italic), pcb::TextFont::Stroke | pcb::TextFont::StrokeAltium => (false, false) };
            (family.to_string(), b, i)
        }
        (None, pcb::TextFont::TrueType { family, bold, italic }) => (family.clone(), *bold, *italic),
        (None, stroke @ (pcb::TextFont::Stroke | pcb::TextFont::StrokeAltium)) => {
            if bold == Some(true) || italic == Some(true) {
                return Err(Error::Refused(format!("bold and italic are TrueType styles: give a font too, e.g. \"font\": \"Inter\" ({families})")));
            }
            return Ok(stroke.clone());
        }
    };
    Ok(pcb::TextFont::TrueType { family, bold: bold.unwrap_or(b0), italic: italic.unwrap_or(i0) })
}

/// Whether layer `l` is read from below, on a board whose bottom copper is `last`.
fn from_below(l: pcb::Layer, last: pcb::Layer) -> bool {
    l == last || matches!(l, pcb::Layer::BottomOverlay | pcb::Layer::BottomPaste | pcb::Layer::BottomSolder)
}

/// Whether text on layer `l` is mirrored, to read from below. Refused where no text can go.
pub(super) fn text_side(b: &pcb::Board, l: pcb::Layer) -> Result<bool> {
    if let Some(name) = copper::plane(b, l) {
        return Err(Error::Refused(format!("{name} is an internal plane, which takes no text: put it on a signal layer, top_silk or mechanical1")));
    }
    if matches!(l, pcb::Layer::KeepOut | pcb::Layer::MultiLayer) {
        return Err(Error::Refused("text goes on one layer: top_silk, bottom_silk, mechanical1 and so on, a mask or paste layer, or a copper layer".into()));
    }
    Ok(from_below(l, pcb::Layer::Copper(b.stack.copper_count().max(2) as u8 - 1)))
}

/// Put `t`, from a board whose bottom copper is `was_last`, on `layer` of one whose bottom copper
/// is `last` (the same board unless pasted). Crossing to the other side flips
/// `mirror` so the text still reads, and with `keep_place` moves the anchor by the text width, as
/// pcb.place.text does, so it stays where it was as seen from the top.
pub(super) fn move_text(t: &mut pcb::Text, layer: pcb::Layer, was_last: pcb::Layer, last: pcb::Layer, keep_place: bool) {
    if from_below(t.layer, was_last) != from_below(layer, last) {
        if keep_place {
            if t.on_baseline && !t.font.is_stroke() {
                let box_of = |mirror: bool| -> Option<Rect> {
                    let text = pcb::Text { at: pt(0, 0), mirror, ..t.clone() };
                    let r: Rect = coppercraft_gerber::font::board_outline(&text).iter().flat_map(|p| p.outline.iter().copied()).collect();
                    (!r.is_empty()).then_some(r)
                };
                if let (Some(was), Some(now)) = (box_of(t.mirror), box_of(!t.mirror)) {
                    t.at = t.at + (was.min - now.min);
                }
            } else {
                let along = pt(text_width(&t.text, &t.font, t.height, t.wide()), 0).rotated(t.angle);
                t.at = if t.mirror { t.at - along } else { t.at + along };
            }
        }
        t.mirror = !t.mirror;
    }
    t.layer = layer;
}

/// The width of `text` in `font` at `height` and `width` per character, as it will plot.
pub(crate) fn text_width(text: &str, font: &pcb::TextFont, height: Coord, width: Coord) -> Coord {
    match font {
        pcb::TextFont::Stroke | pcb::TextFont::StrokeAltium => coppercraft_gerber::font::strokes_sized(text, height, width, false, font.altium_spacing()).iter().flat_map(|(p, q)| [p.x, q.x]).max().unwrap_or(0),
        pcb::TextFont::TrueType { family, bold, italic } => coppercraft_gerber::ttf::advance_sized(text, family, *bold, *italic, width),
    }
}

cmd!(PCB_PLACE_TEXT, "pcb.place.text", "String", "Place text on the board: on silkscreen (`top_silk`, the default, or `bottom_silk`), a mechanical layer (`mechanical1`), copper (`top`, `bottom`), or a mask or paste layer. `at` is the text's lower left corner as seen from the top; bottom-side text is mirrored so it reads from below and still starts at `at`. `height` is the letter height, `width` (default the height) how wide each letter is, for condensed or stretched text, and `stroke` must be above zero. `font` is `stroke` (single-line, the default unless the board's options set another) or a TrueType family (`Inter`, `JetBrains Mono`) with optional `bold` and `italic`; TrueType height is the whole letter cell, descenders included. The text can show values that follow the design: `{Board}`, `{Rev}`, `{Date}`, `{Layers}`, `{BoardX}`..., as pcb.panel.auto lists them, and project parameters by name.", edits: true,
    example: json!({"board": 0, "at": ["2mm", "2mm"], "text": "REV A", "layer": "top_silk", "height": "1mm", "rotation": 0, "font": "Inter", "bold": true}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, at: P, text: String, layer: Option<LayerArg>, height: Option<Len>, width: Option<Len>, stroke: Option<Len>, #[serde(default)] rotation: f64, mirror: Option<bool>, font: Option<String>, bold: Option<bool>, italic: Option<bool> }
        let a: A = params("pcb.place.text", v)?;
        if a.text.trim().is_empty() {
            return Err(Error::Refused("the text is empty".into()));
        }
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let l = layer(b, a.layer.as_ref().unwrap_or(&LayerArg::S("top_silk".into())))?;
        let below = text_side(b, l)?;
        let height = a.height.map_or(mm(1.0), |h| h.0);
        if height < mm(0.5) {
            return Err(Error::Refused("text under 0.5 mm high will not print legibly (most fabs want 0.8 mm or more)".into()));
        }
        if a.width.is_some_and(|w| w.0 <= 0) {
            return Err(Error::Refused("text `width` must be more than 0, such as \"1mm\"".into()));
        }
        let mirror = a.mirror.unwrap_or(below);
        let stroke = a.stroke.map_or(default_stroke(height), |w| w.0);
        if stroke <= 0 {
            return Err(Error::Refused("text `stroke` must be more than 0, e.g. \"0.15mm\"".into()));
        }
        let base = b.options.as_ref().map(|o| o.text_font.clone()).unwrap_or_default();
        let font = font_arg(&base, a.font.as_deref(), a.bold, a.italic)?;
        // A value shows as what it stands for now.
        let values = coppercraft_model::frame::Fields::of_board(&s.project, a.board);
        super::strip_text::check(&s.project, &values, &a.text)?;
        let width = a.width.map(|w| w.0);
        push(s, a.board, None, pcb::Kind::Text(text_item(&values, NewText { at: a.at.pt(), text: a.text, height, width, stroke, layer: l, rotation: a.rotation, mirror, font })))
    });

cmd!(PCB_SET_TEXT, "pcb.set_text", "Edit String", "Change a free board text item (by `id`): its text (with values such as `{Rev}`, as pcb.place.text), height, width, layer, rotation, position, or `font` (`stroke` or a TrueType family, with `bold` and `italic`).", edits: true,
    example: json!({"board": 0, "id": 40, "text": "REV B", "height": "1.2mm", "font": "JetBrains Mono"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, id: u64, text: Option<String>, height: Option<Len>, width: Option<Len>, layer: Option<LayerArg>, rotation: Option<f64>, at: Option<P>, font: Option<String>, bold: Option<bool>, italic: Option<bool> }
        let a: A = params("pcb.set_text", v)?;
        if let Some(x) = &a.text {
            super::strip_text::check(&s.project, &coppercraft_model::frame::Fields::of_board(&s.project, a.board), x)?;
        }
        if a.width.is_some_and(|w| w.0 <= 0) {
            return Err(Error::Refused("text `width` must be more than 0, such as \"1mm\"".into()));
        }
        let b = board_mut(s, a.board)?;
        let l = a.layer.as_ref().map(|l| layer(b, l)).transpose()?;
        let last = pcb::Layer::Copper(b.stack.copper_count().max(2) as u8 - 1);
        let item = b.items.iter_mut().find(|i| i.id == Id(a.id)).ok_or_else(|| Error::Refused(format!("no board item {} (inspect.list lists them)", a.id)))?;
        // Text on a panel's strip keeps its anchor whichever side it is on.
        let anchored = coppercraft_model::panel::strip_text(item).is_some();
        let pcb::Kind::Text(t) = &mut item.kind else { return Err(Error::Refused(format!("item {} is not text", a.id))) };
        if let Some(x) = a.text { t.text = x }
        if let Some(h) = a.height {
            t.height = h.0;
            t.stroke = default_stroke(h.0);
        }
        t.width = a.width.map(|w| w.0).or(t.width).filter(|w| *w != t.height);
        if let Some(r) = a.rotation { t.angle = r.rem_euclid(360.0) }
        if a.font.is_some() || a.bold.is_some() || a.italic.is_some() {
            t.font = font_arg(&t.font, a.font.as_deref(), a.bold, a.italic)?;
            t.on_baseline &= !t.font.is_stroke();
        }
        // After the other changes, so the width is that of the text as it will be. A given `at`
        // is taken as it is.
        if let Some(l) = l { move_text(t, l, last, last, a.at.is_none() && !anchored) }
        if let Some(p) = a.at { t.at = p.pt() }
        Ok(json!({}))
    });

cmd!(PCB_TEXT_MOVE, "pcb.text.move", "Move Designator", "Move a component's designator (or `which: \"comment\"` for its value text) on the silkscreen: to `at`, or by `dx`, `dy`, with an optional `rotation` as seen on the board. Automatic placement then leaves it alone, until `reset: true` puts it back beside its part.", edits: true,
    example: json!({"board": 0, "designator": "R1", "dx": 0, "dy": "1mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, designator: String, #[serde(default)] which: Option<String>, at: Option<P>, dx: Option<Len>, dy: Option<Len>, rotation: Option<f64>, #[serde(default)] reset: bool }
        let a: A = params("pcb.text.move", v)?;
        let b = board_mut(s, a.board)?;
        let c = b.components.iter_mut().find(|c| c.designator == a.designator).ok_or_else(|| Error::Refused(format!("no component {} on the board (update the PCB first)", a.designator)))?;
        let comment = a.which.as_deref().is_some_and(|w| w.eq_ignore_ascii_case("comment") || w.eq_ignore_ascii_case("value"));
        if a.reset {
            let id = c.id;
            super::texts::reset(b, id, comment)?;
            return Ok(json!({"autoposition": true}));
        }
        let pl = c.placement;
        // The silkscreen copy, or the one there is when a footprint has it only on another layer.
        let find = |which: fn(&pcb::Component, &pcb::Text) -> Option<bool>| c.footprint.items.iter().position(|i| matches!(&i.kind, pcb::Kind::Text(t) if which(c, t) == Some(comment)));
        let silk = find(part_text::silk_text);
        let at = silk.or_else(|| find(part_text::board_text));
        let item = at.map(|i| &mut c.footprint.items[i])
            .ok_or_else(|| Error::Refused(format!("{} has no {} text on its footprint", a.designator, if comment { "comment" } else { "designator" })))?;
        let pcb::Kind::Text(t) = &mut item.kind else { unreachable!() };
        let world = pl.apply(t.at);
        let to = match (a.at, a.dx, a.dy) {
            (Some(p), _, _) => p.pt(),
            (None, dx, dy) => world + pt(dx.map_or(0, |d| d.0), dy.map_or(0, |d| d.0)),
        };
        t.at = pl.unapply(to);
        if let Some(r) = a.rotation {
            // World angle back into the footprint frame (see Placement::angle).
            let d = r - pl.rotation;
            t.angle = (if pl.mirror { 180.0 - d } else { d }).rem_euclid(360.0);
        }
        if silk.is_some() {
            part_text::set_by_hand(c, comment, true);
        }
        Ok(json!({"at": to}))
    });

// ---- fills and keepouts

cmd!(PCB_PLACE_FILL, "pcb.place.fill", "Fill", "Place a solid rectangle from corner `a` to corner `b` on any layer (copper by default), optionally on a `net` when it is copper (a heat-sink pad, a shield area). On a mask or paste layer it opens the mask or adds paste; on a mechanical layer it is drawing.", edits: true,
    example: json!({"board": 0, "layer": "top", "a": ["5mm", "5mm"], "b": ["10mm", "8mm"], "net": "GND"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, layer: Option<LayerArg>, a: P, b: P, net: Option<String> }
        let a: A = params("pcb.place.fill", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let l = layer(b, a.layer.as_ref().unwrap_or(&LayerArg::N(0)))?;
        if a.net.is_some() && !matches!(l, pcb::Layer::Copper(_)) {
            return Err(Error::Refused("only copper carries a net: leave `net` out, or put the fill on a copper layer".into()));
        }
        let r = Rect::new(a.a.pt(), a.b.pt());
        if r.width() == 0 || r.height() == 0 {
            return Err(Error::Refused("the fill has no area: give two opposite corners".into()));
        }
        push(s, a.board, a.net, pcb::Kind::Fill { layer: l, a: r.min, b: r.max, angle: 0.0 })
    });

cmd!(PCB_PLACE_KEEPOUT, "pcb.place.keepout", "Keepout", "Mark an area where no copper may go: a rectangle from `a` to `b`, or a polygon through `points`, on one copper layer or every layer (`layer`: \"all\", the default). design.check reports copper inside it.", edits: true,
    example: json!({"board": 0, "a": ["20mm", "0mm"], "b": ["30mm", "5mm"], "layer": "all"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, a: Option<P>, b: Option<P>, #[serde(default)] points: Vec<P>, layer: Option<LayerArg> }
        let a: A = params("pcb.place.keepout", v)?;
        let ring = match (a.a, a.b) {
            (Some(p), Some(q)) => {
                let r = Rect::new(p.pt(), q.pt());
                Polygon::rect(r).outline
            }
            _ => a.points.iter().map(|p| p.pt()).collect(),
        };
        let ring = super::areas::clean_ring(ring, "keepout", "give corners `a` and `b`, or three or more `points`")?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let l = layer(b, a.layer.as_ref().unwrap_or(&LayerArg::S("all".into())))?;
        if !matches!(l, pcb::Layer::Copper(_) | pcb::Layer::KeepOut) {
            return Err(Error::Refused("a keepout goes on a copper layer or \"all\"".into()));
        }
        push(s, a.board, None, pcb::Kind::Region { layer: l, polygon: Polygon::new(ring), kind: pcb::RegionKind::KeepOut })
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb;
    use serde_json::{Value, json};

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s
    }

    #[test]
    fn a_bottom_designator_moved_reads_the_way_asked() {
        for part in [0.0, 45.0, 90.0] {
            let mut s = crate::session();
            s.run("pcb.board.add", serde_json::json!({"name": "Main"})).unwrap();
            s.run("pcb.place.footprint", serde_json::json!({"board": 0, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R1", "bottom": true, "rotation": part})).unwrap();
            for command in ["pcb.text.move", "edit.align.position_component_text"] {
                let params = match command {
                    "pcb.text.move" => serde_json::json!({"board": 0, "designator": "R1", "rotation": 0}),
                    _ => serde_json::json!({"board": 0, "designators": ["R1"], "designator": "top"}),
                };
                s.run(command, params).unwrap();
                let c = &s.project.boards[0].components[0];
                assert!(c.placement.mirror);
                let t = c.footprint.items.iter().find_map(|i| match &i.kind {
                    pcb::Kind::Text(t) if t.text == "R1" || t.text == ".Designator" => Some(t),
                    _ => None,
                }).unwrap();
                let placed = coppercraft_gerber::font::placed_text(&pcb::Text { text: "R1".into(), ..t.clone() }, &c.placement.xf());
                // As free bottom text at the same anchor, reading left to right.
                let free = pcb::Text { angle: 0.0, mirror: true, ..placed.clone() };
                assert_eq!(coppercraft_gerber::font::board_text(&placed), coppercraft_gerber::font::board_text(&free), "{command}, part at {part}");
            }
        }
    }

    #[test]
    fn polygon_outline_rounds_corners_and_refuses_bad_shapes() {
        let mut s = board();
        let r = s.run("pcb.outline.polygon", json!({"points": [[0, 0], ["40mm", 0], ["40mm", "20mm"], ["20mm", "30mm"], [0, "20mm"]], "corner_radius": "1mm"})).unwrap();
        assert_eq!(r["edges"], 10);
        let b = &s.project.boards[0];
        // Edges chain end to start, closing the loop.
        let ends: Vec<(coppercraft_model::geom::Point, coppercraft_model::geom::Point)> = b.outline.iter().map(|e| match e {
            pcb::Edge::Line { a, b } => (*a, *b),
            pcb::Edge::Arc { arc } => (arc.start_point(), arc.end_point()),
        }).collect();
        for i in 0..ends.len() {
            let (_, e) = ends[i];
            let (n, _) = ends[(i + 1) % ends.len()];
            assert!(e.distance(n) < 5.0, "gap after edge {i}: {e:?} -> {n:?}");
        }
        // The first corner's arc bulges inward of the sharp corner, with a quarter turn.
        let pcb::Edge::Arc { arc } = &b.outline[1] else { panic!("{:?}", b.outline[1]) };
        assert!((arc.sweep - 90.0).abs() < 1e-6, "{arc:?}");
        assert_eq!(arc.centre, pt(mm(39.0), mm(1.0)));
        // Sharp corners: one line per side.
        assert_eq!(s.run("pcb.outline.polygon", json!({"points": [[0, 0], ["10mm", 0], ["0", "10mm"]]})).unwrap()["edges"], 3);
        let before = s.project.clone();
        let bow = s.run("pcb.outline.polygon", json!({"points": [[0, 0], ["10mm", "10mm"], ["10mm", 0], [0, "10mm"]]})).unwrap_err().to_string();
        assert!(bow.contains("crosses"), "{bow}");
        assert!(s.run("pcb.outline.polygon", json!({"points": [[0, 0], ["10mm", 0]]})).unwrap_err().to_string().contains("three"));
        assert!(s.run("pcb.outline.polygon", json!({"points": [[0, 0], ["2mm", 0], ["0", "2mm"]], "corner_radius": "3mm"})).unwrap_err().to_string().contains("radius"));
        assert_eq!(s.project, before);
    }

    #[test]
    fn a_font_command_takes_either_stroke_spacing_by_name() {
        let font = |base: &pcb::TextFont, f| super::font_arg(base, f, None, None).ok();
        let (new, altium) = (pcb::TextFont::Stroke, pcb::TextFont::StrokeAltium);
        assert_eq!(font(&new, Some("stroke (Altium spacing)")), Some(altium.clone()));
        assert_eq!(font(&altium, Some("stroke")), Some(new.clone()));
        assert_eq!(font(&altium, None), Some(altium));
        assert_eq!(font(&new, Some("stroke bold")), None);
    }

    #[test]
    fn text_takes_a_truetype_font_and_the_boards_default() {
        let mut s = board();
        let tt = |f: &str, b: bool, i: bool| pcb::TextFont::TrueType { family: f.into(), bold: b, italic: i };
        let font = |s: &Session, id: &serde_json::Value| match &s.project.boards[0].items.iter().find(|i| i.id.0 == id.as_u64().unwrap()).unwrap().kind {
            pcb::Kind::Text(t) => t.font.clone(),
            _ => panic!(),
        };
        let a = s.run("pcb.place.text", json!({"at": [0, 0], "text": "A"})).unwrap();
        assert_eq!(font(&s, &a["id"]), pcb::TextFont::Stroke);
        let b = s.run("pcb.place.text", json!({"at": [0, 0], "text": "B", "font": "inter", "bold": true})).unwrap();
        assert_eq!(font(&s, &b["id"]), tt("Inter", true, false));
        s.run("pcb.set_text", json!({"id": b["id"], "italic": true})).unwrap();
        assert_eq!(font(&s, &b["id"]), tt("Inter", true, true));
        s.run("pcb.set_text", json!({"id": b["id"], "font": "stroke"})).unwrap();
        assert_eq!(font(&s, &b["id"]), pcb::TextFont::Stroke);
        // Refused with the fix: unknown families name the bundled ones; bold needs TrueType.
        let e = s.run("pcb.place.text", json!({"at": [0, 0], "text": "C", "font": "Arial"})).unwrap_err().to_string();
        assert!(e.contains("Inter") && e.contains("JetBrains Mono"), "{e}");
        assert!(s.run("pcb.place.text", json!({"at": [0, 0], "text": "C", "bold": true})).is_err());
        // The board's default font goes to new text.
        let o = s.run("pcb.board.options", json!({"text_font": "JetBrains Mono"})).unwrap();
        assert_eq!(o["text_font"]["font"], "JetBrains Mono");
        let c = s.run("pcb.place.text", json!({"at": [0, 0], "text": "C"})).unwrap();
        assert_eq!(font(&s, &c["id"]), tt("JetBrains Mono", false, false));
        // Mirrored TrueType text keeps `at` as its lower left corner seen from the top.
        let d = s.run("pcb.place.text", json!({"at": ["5mm", 0], "text": "MM", "layer": "bottom_silk", "font": "Inter"})).unwrap();
        let pcb::Kind::Text(t) = &s.project.boards[0].items.iter().find(|i| i.id.0 == d["id"].as_u64().unwrap()).unwrap().kind else { panic!() };
        let r: coppercraft_model::geom::Rect = coppercraft_gerber::font::board_outline(t).iter().flat_map(|p| p.outline.clone()).collect();
        assert!((r.min.x - mm(5.0)).abs() < mm(0.2), "{r:?}");
    }

    #[test]
    fn project_font_is_the_starting_font_for_sheets_boards_and_text() {
        let tt = |f: &str, b: bool, i: bool| pcb::TextFont::TrueType { family: f.into(), bold: b, italic: i };
        let mut s = crate::session();
        s.run("project.new", json!({"name": "Demo", "font": "Inter"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        assert_eq!(s.project.sheets[0].system_font.face, tt("Inter", false, false));
        assert_eq!(s.project.boards[0].options.as_ref().unwrap().text_font, tt("Inter", false, false));
        // A font given to sch.sheet.add wins over the project's.
        s.run("sch.sheet.add", json!({"name": "Other", "font": "JetBrains Mono"})).unwrap();
        assert_eq!(s.project.sheets[1].system_font.face, tt("JetBrains Mono", false, false));
        // An unknown font is refused and changes nothing.
        let before = s.project.clone();
        let e = s.run("project.font", json!({"font": "Arial"})).unwrap_err().to_string();
        assert!(e.contains("Inter"), "{e}");
        assert_eq!(s.project, before);
        // project.font changes every sheet and board, but not a text with a font of its own.
        let t = s.run("pcb.place.text", json!({"at": [0, 0], "text": "A", "font": "JetBrains Mono"})).unwrap();
        let r = s.run("project.font", json!({"font": "Roboto"})).unwrap();
        assert_eq!((r["font"].as_str(), r["sheets"].as_u64(), r["boards"].as_u64()), (Some("Roboto"), Some(2), Some(1)));
        assert_eq!(s.project.sheets[0].system_font.face, tt("Roboto", false, false));
        assert_eq!(s.project.sheets[1].system_font.face, tt("Roboto", false, false));
        assert_eq!(s.project.boards[0].options.as_ref().unwrap().text_font, tt("Roboto", false, false));
        let pcb::Kind::Text(tx) = &s.project.boards[0].items.iter().find(|i| i.id.0 == t["id"].as_u64().unwrap()).unwrap().kind else { panic!() };
        assert_eq!(tx.font, tt("JetBrains Mono", false, false));
        // With no params it changes nothing and reports the font as it is.
        let before = s.project.clone();
        let r = s.run("project.font", json!({})).unwrap();
        assert_eq!((r["font"].as_str(), r["sheets"].as_u64(), r["boards"].as_u64()), (Some("Roboto"), Some(0), Some(0)));
        assert_eq!(s.project, before);
    }

    #[test]
    fn mirrored_text_uses_the_true_italic_face_advance() {
        let mut session = board();
        let family = "Liberation Serif";
        let text = "AAA";
        let height = mm(1.0);
        let italic = coppercraft_gerber::ttf::advance_styled(text, family, false, true, height);
        assert_ne!(italic, coppercraft_gerber::ttf::advance(text, family, false, height));

        let result = session.run("pcb.place.text", json!({
            "at": ["5mm", 0], "text": text, "layer": "bottom_silk",
            "font": family, "italic": true, "height": "1mm"
        })).unwrap();
        let item = session.project.boards[0].items.iter().find(|item| item.id.0 == result["id"].as_u64().unwrap()).unwrap();
        let pcb::Kind::Text(placed) = &item.kind else { panic!("expected board text") };
        assert!(placed.mirror);
        assert_eq!(placed.at, pt(mm(5.0) + italic, 0));
    }

    #[test]
    fn a_height_that_reaches_the_width_drops_it() {
        let mut s = board();
        let id = s.run("pcb.place.text", json!({"at": [0, 0], "text": "A", "height": "1mm", "width": "2mm"})).unwrap()["id"].clone();
        let width = |s: &Session| match &s.project.boards[0].items.iter().find(|i| i.id.0 == id.as_u64().unwrap()).unwrap().kind {
            pcb::Kind::Text(t) => t.width,
            _ => panic!(),
        };
        s.run("pcb.set_text", json!({"id": id, "height": "3mm", "width": "3mm"})).unwrap();
        assert_eq!(width(&s), None, "both given: the new height counts");
        s.run("pcb.set_text", json!({"id": id, "width": "2mm"})).unwrap();
        s.run("pcb.set_text", json!({"id": id, "height": "2mm"})).unwrap();
        assert_eq!(width(&s), None);
        s.run("pcb.set_text", json!({"id": id, "width": "1mm"})).unwrap();
        s.run("pcb.text.set", json!({"items": [{"in": "board", "board": 0, "id": id}], "height": "1mm"})).unwrap();
        assert_eq!(width(&s), None);
    }

    #[test]
    fn holes_text_fill_keepout() {
        let mut s = board();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        let h = s.run("pcb.place.hole", json!({"at": ["3.5mm", "3.5mm"], "diameter": "3.2mm"})).unwrap();
        let g = s.run("pcb.place.hole", json!({"at": ["26.5mm", "3.5mm"], "diameter": "3.2mm", "plated": true, "net": "GND"})).unwrap();
        assert!(s.run("pcb.place.hole", json!({"at": [0, 0], "diameter": "3mm", "net": "GND"})).is_err());
        let t = s.run("pcb.place.text", json!({"at": ["2mm", "15mm"], "text": "REV A", "layer": "bottom_silk"})).unwrap();
        s.run("pcb.set_text", json!({"id": t["id"], "text": "REV B"})).unwrap();
        s.run("pcb.place.fill", json!({"layer": "bottom", "a": ["10mm", "10mm"], "b": ["14mm", "12mm"], "net": "GND"})).unwrap();
        s.run("pcb.place.keepout", json!({"a": ["20mm", "10mm"], "b": ["25mm", "15mm"]})).unwrap();
        // Any layer takes a fill, but only copper takes a net.
        assert!(s.run("pcb.place.fill", json!({"layer": "top_silk", "a": [0, 0], "b": ["1mm", "1mm"], "net": "GND"})).is_err());
        let b = &s.project.boards[0];
        let find = |id: &serde_json::Value| b.items.iter().find(|i| i.id.0 == id.as_u64().unwrap()).unwrap();
        let pcb::Kind::Pad(p) = &find(&h["id"]).kind else { panic!() };
        assert!(!p.hole.as_ref().unwrap().plated && p.size.x == mm(3.2));
        let gi = find(&g["id"]);
        let pcb::Kind::Pad(p) = &gi.kind else { panic!() };
        assert_eq!((p.size.x, p.net, gi.net), (mm(4.2), b.net("GND"), b.net("GND")));
        let pcb::Kind::Text(tx) = &find(&t["id"]).kind else { panic!() };
        assert!(tx.text == "REV B" && tx.mirror && tx.layer == pcb::Layer::BottomOverlay);
        let files = coppercraft_gerber::render(b, &coppercraft_gerber::Options::default());
        let get = |suffix: &str| files.iter().find(|f| f.0.ends_with(suffix)).unwrap().1.clone();
        assert!(get("NPTH.drl").contains("X3.5Y3.5") && get("PTH.drl").contains("X26.5Y3.5"));
        assert!(get("B_Silkscreen.gbr").matches("D01").count() > 10);
        assert!(get("B_Cu.gbr").contains("G36"));
        // A non-plated hole is not copper, so a track crossing it on no net is not a short.
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["2mm", "3.5mm"], ["5mm", "3.5mm"]], "width": "0.2mm"})).unwrap();
        let b = &s.project.boards[0];
        assert_eq!(coppercraft_drc::check(b).iter().filter(|v| v.kind == coppercraft_drc::Kind::Short).count(), 0);
    }

    #[test]
    fn designator_moves_in_world_coordinates() {
        let mut s = board();
        s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["10mm", "5mm"], "rotation": 90, "designator": "R1"})).unwrap();
        let r = s.run("pcb.text.move", json!({"designator": "R1", "at": ["12mm", "5mm"], "rotation": 0})).unwrap();
        assert_eq!(r["at"], json!({"x": mm(12.0), "y": mm(5.0)}));
        let c = &s.project.boards[0].components[0];
        let t = c.footprint.items.iter().find_map(|i| if let pcb::Kind::Text(t) = &i.kind { Some(t) } else { None }).unwrap();
        assert_eq!(c.placement.apply(t.at), pt(mm(12.0), mm(5.0)));
        assert_eq!(c.placement.angle(t.angle), 0.0);
        assert!(s.run("pcb.text.move", json!({"designator": "R9", "dx": "1mm"})).unwrap_err().to_string().contains("R9"));
    }

    #[test]
    fn text_moved_to_the_other_side_still_reads_and_stays_put() {
        let mut s = board();
        let id = s.run("pcb.place.text", json!({"at": ["10mm", "10mm"], "text": "REV A", "rotation": 90})).unwrap()["id"].as_u64().unwrap();
        let text = |s: &Session, id: u64| match &s.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap().kind {
            pcb::Kind::Text(t) => t.clone(),
            _ => panic!(),
        };
        let extent = |t: &pcb::Text| coppercraft_gerber::font::board_outline(t).iter().flat_map(|p| p.outline.clone()).collect::<coppercraft_model::geom::Rect>();
        let top = text(&s, id);
        let clip = s.run("edit.copy", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap()["clipboard"].clone();
        let same_place = |t: &pcb::Text| {
            let (a, b) = (extent(&top), extent(t));
            assert!((a.min.x - b.min.x).abs() < mm(0.2) && (a.min.y - b.min.y).abs() < mm(0.2), "{a:?} {b:?}");
        };

        for layer in ["bottom_silk", "bottom"] {
            s.run("pcb.set_text", json!({"id": id, "layer": layer})).unwrap();
            assert!(text(&s, id).mirror, "{layer}");
            same_place(&text(&s, id));
        }
        s.run("pcb.set_text", json!({"id": id, "layer": "top_silk"})).unwrap();
        assert_eq!(text(&s, id), top);

        // Paste Special onto the other side, at the copy's own reference point.
        let at = clip["at"].clone();
        s.run("edit.paste_special", json!({"clipboard": clip, "at": [at["x"], at["y"]], "layer": "bottom_silk"})).unwrap();
        let pasted = s.project.boards[0].items.last().unwrap().id.0;
        assert!(text(&s, pasted).mirror);
        same_place(&text(&s, pasted));
    }
    #[test]
    fn baseline_text_moved_to_the_other_side_stays_put() {
        for angle in [0.0, 90.0, 180.0] {
            let mut s = board();
            let id = s.run("pcb.place.text", json!({"at": ["10mm", "10mm"], "text": "I", "rotation": angle, "height": "4mm", "font": "Liberation Sans"})).unwrap()["id"].as_u64().unwrap();
            if let pcb::Kind::Text(t) = &mut s.project.boards[0].items.iter_mut().find(|i| i.id.0 == id).unwrap().kind {
                t.on_baseline = true;
            }
            let text = |s: &Session, id: u64| match &s.project.boards[0].items.iter().find(|i| i.id.0 == id).unwrap().kind {
                pcb::Kind::Text(t) => t.clone(),
                _ => panic!(),
            };
            let extent = |t: &pcb::Text| coppercraft_gerber::font::board_outline(t).iter().flat_map(|p| p.outline.clone()).collect::<coppercraft_model::geom::Rect>();
            let top = text(&s, id);
            let same_place = |t: &pcb::Text| {
                let (a, b) = (extent(&top), extent(t));
                assert!((a.min.x - b.min.x).abs() <= 2 && (a.min.y - b.min.y).abs() <= 2, "{angle}: {a:?} {b:?}");
            };
            for layer in ["bottom_silk", "bottom"] {
                s.run("pcb.set_text", json!({"id": id, "layer": layer})).unwrap();
                assert!(text(&s, id).mirror, "{angle} {layer}");
                same_place(&text(&s, id));
            }
            s.run("pcb.set_text", json!({"id": id, "layer": "top_silk"})).unwrap();
            assert_eq!(text(&s, id), top, "{angle}");
        }
    }

    /// A copper layer goes by its name in the stack, and an internal plane takes no track (#839).
    #[test]
    fn a_track_goes_on_a_layer_by_its_stack_name_but_not_on_a_plane() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.stackup", json!({"board": 0, "layers": ["Top Layer", {"name": "GND", "kind": "plane"}, "Signal 2", "Bottom Layer"]})).unwrap();
        let line = |s: &mut Session, layer: Value| s.run("pcb.place.line", json!({"board": 0, "layer": layer, "width": "0.2mm", "points": [["1mm", "1mm"], ["5mm", "1mm"]]}));
        for (layer, at) in [(json!(0), 0), (json!("signal_2"), 2), (json!("Bottom Layer"), 3), (json!("bottom"), 3)] {
            line(&mut s, layer).unwrap();
            assert!(matches!(s.project.boards[0].items.last().unwrap().kind, pcb::Kind::Track { layer: pcb::Layer::Copper(n), .. } if n == at));
        }
        for (layer, why) in [(json!("GND"), "GND is an internal plane"), (json!(1), "GND is an internal plane"), (json!("top_silk"), "not a copper layer"), (json!("multilayer"), "not a copper layer"), (json!(9), "no copper layer 9"), (json!("PWR"), "`pwr` is not a layer")] {
            let e = line(&mut s, layer).unwrap_err().to_string();
            assert!(e.contains(why), "{e}");
        }
        assert_eq!(s.project.boards[0].items.len(), 4);
    }
}
