//! The cross-section beside the Layer Stack Manager's table: one band per stack row, top to
//! bottom, with the row's name on the left, its thickness and Dk on the right, the finished
//! thickness as a dimension, a plated through hole, and the blind or buried via spans the board
//! really has. [`layout`] is plain arithmetic so it can be tested; [`paint`] draws what it says.

use super::len_text;
use coppercraft_model::geom::Coord;
use coppercraft_model::pcb::{self, StackKind, StackLayer};
use egui::{Color32, FontId, Painter, Pos2, Rect, Stroke, Vec2, pos2};

/// The least height of a band that has a thickness, so thin copper stays visible.
pub const MIN_BAND: f32 = 5.0;
/// The most, so the core of a two-layer board does not swallow the picture.
pub const MAX_BAND: f32 = 84.0;
/// A row with no thickness (paste) is a line this thick.
pub const LINE: f32 = 2.0;
/// Silkscreen with no thickness is drawn this high, so its colour shows.
const SILK: f32 = 7.0;
/// What shows between the tracks of a signal layer: the same behind every layer and in both
/// themes, unlike any board material, so each copper layer reads as a row of its own.
const GAP: Color32 = Color32::from_rgb(0x3a, 0x3f, 0x49);
/// The drawing hides when it would be narrower than this.
pub const MIN_WIDTH: f32 = 250.0;
const PAD: f32 = 8.0;
const LEADER: f32 = 18.0;
const DIM: f32 = 30.0;
const NOTE: f32 = 22.0;
const VIA_PITCH: f32 = 26.0;
const MIN_BODY: f32 = 80.0;
/// Bands narrower than this give up the details on the right, which the table shows too.
const DETAILED_BODY: f32 = 110.0;
const MAX_BODY: f32 = 340.0;

/// One stack row in the drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct Band {
    pub top: f32,
    pub height: f32,
    /// Where its labels are centred; none when there is no room for them.
    pub label: Option<f32>,
}

/// A via drawn through the bands: its centre and the rows of its first and last copper layer.
#[derive(Debug, Clone, PartialEq)]
pub struct ViaCol {
    pub x: f32,
    pub rows: (usize, usize),
    /// The copper positions it joins, for a blind or buried via; none for the through hole.
    pub span: Option<(u8, u8)>,
}

/// Where everything goes, relative to the drawing's top left corner.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub size: Vec2,
    /// One per stack row, in the table's order.
    pub bands: Vec<Band>,
    /// The left and right edge of the bands.
    pub body: (f32, f32),
    /// The top and bottom of the rows that have a thickness: what the dimension measures.
    pub board: (f32, f32),
    pub vias: Vec<ViaCol>,
    /// The spans left out because the bands are too narrow for them.
    pub hidden_spans: usize,
    /// The height of one label line.
    pub line: f32,
    /// The right edge of the names and the left edge of the details.
    pub names: f32,
    pub details: f32,
    /// Whether the details are drawn: a narrow drawing leaves them to the table.
    pub detailed: bool,
    /// The dimension line's x.
    pub dim: f32,
}

/// A stack as it is drawn: with the solder mask and silkscreen the board gets even where its stack
/// lists none, and with the colours the fab is asked for as the material of those rows.
pub struct Drawn {
    pub stack: pcb::LayerStack,
    /// The row of the board's own stack that each drawn row is; none for one that was added.
    rows: Vec<Option<usize>>,
}

impl Drawn {
    pub fn new(b: &pcb::Board, stack: &pcb::LayerStack) -> Self {
        let fab = b.fab.clone().unwrap_or_default();
        let mut rows: Vec<(Option<usize>, StackLayer)> = stack.layers.iter().cloned().enumerate().map(|(i, l)| (Some(i), l)).collect();
        for (kind, name, colour, thickness) in [(StackKind::SolderMask, "Solder", &fab.mask, pcb::DEFAULT_MASK), (StackKind::Overlay, "Silkscreen", &fab.silk, 0)] {
            rows.iter_mut().filter(|r| r.1.kind == kind).for_each(|r| r.1.material.clone_from(colour));
            if rows.iter().any(|r| r.1.kind == kind) || colour.to_ascii_lowercase().contains("none") {
                continue;
            }
            // Mask goes right over the outer copper, silkscreen outside everything.
            let (Some(first), Some(last)) = (rows.iter().position(|r| is_copper(&r.1)), rows.iter().rposition(|r| is_copper(&r.1))) else { continue };
            let (above, below) = if kind == StackKind::SolderMask { (first, last + 1) } else { (0, rows.len()) };
            for (at, side) in [(below, "Bottom"), (above, "Top")] {
                rows.insert(at, (None, StackLayer { layer: None, name: format!("{side} {name}"), kind, thickness, material: colour.clone(), dielectric_constant: None, ply: None, altium: None }));
            }
        }
        let (rows, layers) = rows.into_iter().unzip();
        Self { stack: pcb::LayerStack { layers }, rows }
    }

    /// The row of the board's own stack that drawn row `i` is.
    pub fn own(&self, i: usize) -> Option<usize> {
        self.rows.get(i).copied().flatten()
    }

    /// Where row `i` of the board's own stack is drawn.
    pub fn drawn(&self, i: usize) -> Option<usize> {
        self.rows.iter().position(|r| *r == Some(i))
    }
}

fn is_copper(l: &StackLayer) -> bool {
    matches!(l.kind, StackKind::Signal | StackKind::Plane)
}

/// The band heights for `height` pixels: rows with a thickness share it in proportion, each kept
/// between [`MIN_BAND`] and its own ceiling, [`MAX_BAND`] for the thickest row down to 0.3 of that
/// for a very thin one, so copper stays plainly thinner than the core in a tall window. When even
/// the least does not fit, they share it evenly.
fn heights(stack: &[StackLayer], height: f32) -> Vec<f32> {
    let thick: Vec<f32> = stack.iter().map(|l| l.thickness.max(0) as f32).collect();
    let n = thick.iter().filter(|t| **t > 0.0).count();
    let bare = |i: usize| if stack[i].kind == StackKind::Overlay { SILK } else { LINE };
    let lines: f32 = (0..stack.len()).filter(|i| thick[*i] <= 0.0).map(bare).sum();
    let room = (height - lines).max(n as f32);
    let floor = MIN_BAND.min(room / n.max(1) as f32);
    let thickest = thick.iter().copied().fold(1.0, f32::max);
    let fit = |k: f32| thick.iter().enumerate().map(|(i, t)| if *t > 0.0 { (t * k).clamp(floor, MAX_BAND * (0.3 + 0.7 * t / thickest)) } else { bare(i) }).collect::<Vec<f32>>();
    let thinnest = thick.iter().copied().filter(|t| *t > 0.0).fold(f32::INFINITY, f32::min);
    let (mut lo, mut hi) = (0.0, if thinnest.is_finite() { MAX_BAND / thinnest } else { 0.0 });
    for _ in 0..40 {
        let k = (lo + hi) / 2.0;
        if fit(k).iter().sum::<f32>() > room + lines { hi = k } else { lo = k }
    }
    fit(lo)
}

/// Labels that would overlap are dropped, least important first: paste, silkscreen, solder mask,
/// then dielectrics and last copper; within a kind the thinner band goes first, and of equal ones
/// the one nearer the middle of the stack, so the outer layers keep their names longest.
fn kept_labels(stack: &[StackLayer], heights: &[f32], room: usize) -> Vec<bool> {
    let rank = |k: StackKind| match k {
        StackKind::Paste => 0,
        StackKind::Overlay => 1,
        StackKind::SolderMask => 2,
        StackKind::Dielectric => 3,
        StackKind::Signal | StackKind::Plane => 4,
    };
    let mut order: Vec<usize> = (0..stack.len()).collect();
    order.sort_by(|a, b| {
        let edge = |i: usize| i.min(stack.len() - 1 - i);
        (rank(stack[*b].kind), heights[*b], edge(*a)).partial_cmp(&(rank(stack[*a].kind), heights[*a], edge(*b))).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut keep = vec![false; stack.len()];
    for i in order.into_iter().take(room) {
        keep[i] = true;
    }
    keep
}

/// Label centres as near to `want` (ascending) as they can be while staying `line` apart and
/// inside `lo..hi`. The caller gives no more labels than fit.
fn spread(want: &[f32], line: f32, lo: f32, hi: f32) -> Vec<f32> {
    // Each run of labels pushed together sits centred on what its members asked for.
    let mut runs: Vec<(f32, usize)> = vec![];
    for (i, w) in want.iter().enumerate() {
        runs.push((w - i as f32 * line, 1));
        while runs.len() > 1 {
            let (b, a) = (runs[runs.len() - 1], runs[runs.len() - 2]);
            if a.0 / a.1 as f32 <= b.0 / b.1 as f32 {
                break;
            }
            runs.truncate(runs.len() - 2);
            runs.push((a.0 + b.0, a.1 + b.1));
        }
    }
    let mut out: Vec<f32> = runs.iter().flat_map(|(sum, n)| std::iter::repeat_n(sum / *n as f32, *n)).enumerate().map(|(i, base)| base + i as f32 * line).collect();
    for i in 0..out.len() {
        out[i] = out[i].max(if i == 0 { lo + line / 2.0 } else { out[i - 1] + line });
    }
    for i in (0..out.len()).rev() {
        out[i] = out[i].min(if i + 1 == out.len() { hi - line / 2.0 } else { out[i + 1] - line });
    }
    out
}

/// Lay the stack out in `size`. `line` is the height of a label line, `name_w` and `detail_w` the
/// widest name and detail text, and `spans` the blind and buried spans the board has (copper
/// positions, 0 the top). None when there is nothing to draw or no room to draw it.
pub fn layout(stack: &[StackLayer], spans: &[(u8, u8)], size: Vec2, line: f32, name_w: f32, detail_w: f32) -> Option<Layout> {
    let names = PAD + name_w;
    let left = names + LEADER;
    let body_width = |detail_w: f32| (size.x - left - LEADER - detail_w - DIM - PAD).min(MAX_BODY);
    let detailed = body_width(detail_w) >= DETAILED_BODY;
    let detail_w = if detailed { detail_w } else { 0.0 };
    let width = body_width(detail_w);
    let height = size.y - 2.0 * PAD - NOTE;
    if stack.is_empty() || size.x < MIN_WIDTH || width < MIN_BODY || height < 60.0 {
        return None;
    }
    let body = (left, left + width);
    let hs = heights(stack, height);
    let keep = kept_labels(stack, &hs, (height / line).floor() as usize);
    let mut bands = Vec::with_capacity(stack.len());
    let mut y = PAD;
    for h in &hs {
        bands.push(Band { top: y, height: *h, label: None });
        y += h;
    }
    let kept: Vec<usize> = (0..stack.len()).filter(|i| keep[*i]).collect();
    let want: Vec<f32> = kept.iter().map(|i| bands[*i].top + bands[*i].height / 2.0).collect();
    for (i, at) in kept.iter().zip(spread(&want, line, PAD, PAD + height)) {
        bands[*i].label = Some(at);
    }
    // The note goes right under the bands, not at the foot of a window with room to spare.
    let foot = bands.iter().filter_map(|b| b.label).fold(y, |a, l| a.max(l + line / 2.0));
    let size = Vec2::new(size.x, size.y.min(foot + NOTE + PAD));
    let solid = |i: &usize| stack[*i].thickness > 0;
    let board = match ((0..stack.len()).find(solid), (0..stack.len()).rfind(solid)) {
        (Some(a), Some(b)) => (bands[a].top, bands[b].top + bands[b].height),
        _ => (PAD, y),
    };
    // Vias stand in the right half of the bands, the through hole outermost; tracks keep the left.
    let copper: Vec<usize> = (0..stack.len()).filter(|i| is_copper(&stack[*i])).collect();
    let mut vias = vec![];
    let mut hidden_spans = 0;
    if let (Some(a), Some(b)) = (copper.first(), copper.last()) {
        vias.push(ViaCol { x: body.1 - VIA_PITCH, rows: (*a, *b), span: None });
        let room = ((width * 0.45 - VIA_PITCH) / VIA_PITCH).floor().max(0.0) as usize;
        let mut spans: Vec<(u8, u8)> = spans.iter().copied().filter(|s| s.0 <= s.1 && (s.1 as usize) < copper.len()).collect();
        spans.sort_unstable();
        spans.dedup();
        hidden_spans = spans.len().saturating_sub(room);
        for (k, s) in spans.into_iter().take(room).enumerate() {
            vias.push(ViaCol { x: body.1 - VIA_PITCH * (k as f32 + 2.0), rows: (copper[s.0 as usize], copper[s.1 as usize]), span: Some(s) });
        }
    }
    Some(Layout { size, bands, body, board, vias, hidden_spans, line, names, details: body.1 + LEADER, detailed, dim: body.1 + LEADER + detail_w + DIM / 2.0 })
}

impl Layout {
    /// What lights up behind the name and the details of row `i`: beside the bands, never over them.
    fn label_rects(&self, i: usize) -> Vec<Rect> {
        let Some(y) = self.bands.get(i).and_then(|b| b.label) else { return vec![] };
        let beside = |from: f32, to: f32| Rect::from_min_max(pos2(from, y - self.line / 2.0), pos2(to, y + self.line / 2.0));
        let mut out = vec![beside(PAD / 2.0, self.body.0 - 3.0)];
        if self.detailed {
            out.push(beside(self.body.1 + 3.0, self.dim - DIM / 2.0));
        }
        out
    }

    /// The stack row under `at` (relative to the drawing): a band, or a label beside the bands.
    /// A thin band is easier to hit than it is tall.
    pub fn row_at(&self, at: Pos2) -> Option<usize> {
        if at.x < 0.0 || at.x > self.size.x {
            return None;
        }
        if at.x < self.body.0 || at.x > self.body.1 {
            return self.bands.iter().position(|b| b.label.is_some_and(|y| (at.y - y).abs() <= self.line / 2.0));
        }
        let reach = |b: &Band| ((6.0 - b.height) / 2.0).max(0.0);
        let thin = self.bands.iter().position(|b| b.height < 6.0 && at.y >= b.top - reach(b) && at.y <= b.top + b.height + reach(b));
        thin.or_else(|| self.bands.iter().position(|b| at.y >= b.top && at.y < b.top + b.height))
    }
}

/// What a row says on the right: its thickness (copper as a weight too), a dielectric's Dk and
/// glass style, and the colour of solder mask and silkscreen (see [`Drawn`]).
pub fn detail(l: &StackLayer, mm: bool) -> [String; 3] {
    let none = String::new;
    let colour = if matches!(l.kind, StackKind::SolderMask | StackKind::Overlay) { l.material.clone() } else { none() };
    if l.thickness <= 0 {
        return [none(), none(), colour];
    }
    let t = len_text(l.thickness, mm);
    if is_copper(l) {
        return [format!("{} ({t})", oz(l.thickness)), none(), none()];
    }
    let glass = l.material.strip_suffix(" prepreg").filter(|g| g.starts_with(|c: char| c.is_ascii_digit())).unwrap_or("");
    let dk = l.dielectric_constant.filter(|_| l.kind == StackKind::Dielectric).map_or(none(), |dk| format!("Dk {dk:.2}"));
    [t, dk, if colour.is_empty() { glass.into() } else { colour }]
}

/// The Dk values nobody publishes, one per stack row.
#[derive(Default, Clone)]
pub struct Assumed {
    pub rows: Vec<bool>,
}

impl Assumed {
    /// The stack rows of the dielectrics in `which`, counted from the top.
    pub fn new(stack: &[StackLayer], which: &[usize]) -> Self {
        let mut n = 0;
        let rows = stack.iter().map(|l| l.kind == StackKind::Dielectric && { n += 1; which.contains(&(n - 1)) }).collect();
        Self { rows }
    }

    pub fn at(&self, i: usize) -> bool {
        self.rows.get(i).copied().unwrap_or(false)
    }

    pub fn any(&self) -> bool {
        self.rows.contains(&true)
    }

    /// Where only some are assumed, the word stands beside them.
    fn word(&self, stack: &[StackLayer]) -> &'static str {
        let all = stack.iter().enumerate().all(|(i, l)| l.kind != StackKind::Dielectric || self.at(i));
        if all { "" } else { " assumed" }
    }
}

/// The details of row `i` in one run, an assumed Dk in amber.
fn detail_job(stack: &[StackLayer], i: usize, mm: bool, assumed: &Assumed, font: &FontId, ink: Color32, amber: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let [t, dk, glass] = detail(&stack[i], mm);
    let (dk, dk_ink) = if assumed.at(i) { (dk + assumed.word(stack), amber) } else { (dk, ink) };
    for (text, ink) in [(t, ink), (dk, dk_ink), (glass, ink)] {
        if !text.is_empty() {
            let gap = if job.is_empty() { 0.0 } else { 7.0 };
            job.append(&text, gap, egui::TextFormat::simple(font.clone(), ink));
        }
    }
    job
}

/// [`layout`] for a stack whose labels are `line` high, measured in the app's font.
pub fn fit(ui: &egui::Ui, stack: &[StackLayer], spans: &[(u8, u8)], size: Vec2, line: f32, mm: bool, assumed: &Assumed) -> Option<Layout> {
    let font = FontId::proportional(line - 3.0);
    let name_w = stack.iter().map(|l| ui.painter().layout_no_wrap(l.shown().to_string(), font.clone(), Color32::WHITE).size().x).fold(0.0, f32::max).min(150.0);
    let widest = |stack: &[StackLayer]| (0..stack.len()).map(|i| ui.painter().layout_job(detail_job(stack, i, mm, assumed, &font, Color32::WHITE, Color32::WHITE)).size().x).fold(0.0, f32::max);
    let mut detail_w = widest(stack);
    let room = size.x - 2.0 * (PAD + LEADER) - name_w - DIM - DETAILED_BODY;
    if detail_w > room {
        // A long glass name is cut short before the thicknesses and Dk values are given up.
        let bare: Vec<StackLayer> = stack.iter().map(|l| StackLayer { material: String::new(), ..l.clone() }).collect();
        detail_w = if widest(&bare) <= room { room } else { detail_w };
    }
    layout(stack, spans, size, line, name_w, detail_w)
}

/// A copper thickness as a weight: 35 um is 1oz.
pub fn oz(t: Coord) -> String {
    format!("{}oz", ((t as f64 / 35_000.0) * 100.0).round() / 100.0)
}

/// The blind and buried spans of a board's vias, free and in footprints, as copper positions.
pub fn blind_spans(b: &pcb::Board) -> Vec<(u8, u8)> {
    let spans: std::collections::BTreeSet<(u8, u8)> = coppercraft_gerber::drills(b).into_iter().filter_map(|d| d.span).collect();
    spans.into_iter().collect()
}

/// The line under the drawing: it is not to scale, and which holes it shows.
pub fn note(lay: &Layout) -> String {
    let spans: Vec<String> = lay.vias.iter().filter_map(|v| v.span.map(coppercraft_gerber::span_name)).collect();
    let more = if lay.hidden_spans > 0 { format!(" and {} more", lay.hidden_spans) } else { String::new() };
    match (lay.vias.is_empty(), spans.is_empty() && lay.hidden_spans == 0) {
        (true, _) => "Not to scale".into(),
        (false, true) => "Not to scale. Plated through hole shown.".into(),
        (false, false) => format!("Not to scale. Through hole, and the board's blind and buried vias: {}{more}.", spans.join(", ")),
    }
}

/// The colours the drawing uses, from the board and the theme.
pub struct Colors {
    /// One per stack row.
    pub rows: Vec<Color32>,
    pub plating: Color32,
    pub page: Color32,
    pub ink: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub hover: Color32,
    /// For an assumed Dk.
    pub amber: Color32,
    pub assumed: Assumed,
}

/// The track pieces of signal layer `n`, as fractions of the track area: three patterns in turn.
fn tracks(n: usize) -> [(f32, f32); 3] {
    [[(0.06, 0.24), (0.34, 0.46), (0.58, 0.88)], [(0.04, 0.16), (0.26, 0.58), (0.70, 0.92)], [(0.12, 0.38), (0.48, 0.60), (0.72, 0.90)]][n % 3]
}

/// The printed pieces of a silkscreen row, as fractions of the bands' width.
const PRINT: [(f32, f32); 3] = [(0.08, 0.20), (0.23, 0.30), (0.36, 0.50)];

fn paint_band(p: &Painter, o: Vec2, lay: &Layout, stack: &[StackLayer], c: &Colors, i: usize, signal: usize) {
    let (b, l) = (&lay.bands[i], &stack[i]);
    let r = Rect::from_min_max(pos2(lay.body.0, b.top), pos2(lay.body.1, b.top + b.height)).translate(o);
    if l.kind == StackKind::Overlay {
        // Outline print close to the page's brightness so it still shows.
        let edge = if (c.rows[i].intensity() - c.page.intensity()).abs() < 0.25 { Stroke::new(1.0, c.dim) } else { Stroke::NONE };
        for (a, z) in PRINT {
            let ink = Rect::from_x_y_ranges(r.left() + r.width() * a..=r.left() + r.width() * z, r.y_range());
            p.rect(ink, 0.0, c.rows[i], edge, egui::StrokeKind::Inside);
        }
        return;
    }
    if l.kind != StackKind::Signal {
        p.rect_filled(r, 0.0, c.rows[i]);
        return;
    }
    p.rect_filled(r, 0.0, GAP);
    let piece = |x0: f32, x1: f32| p.rect_filled(Rect::from_min_max(pos2(x0, r.top()), pos2(x1, r.bottom())), 0.0, c.rows[i]);
    let area = r.width() * 0.5;
    for (a, z) in tracks(signal) {
        piece(r.left() + area * a, r.left() + area * z);
    }
    // A pad round each via that reaches this layer.
    for v in lay.vias.iter().filter(|v| v.rows.0 <= i && i <= v.rows.1) {
        piece(o.x + v.x - 10.0, o.x + v.x + 10.0);
    }
}

fn paint_via(p: &Painter, o: Vec2, lay: &Layout, c: &Colors, v: &ViaCol) {
    let (a, b) = (&lay.bands[v.rows.0], &lay.bands[v.rows.1]);
    // The through hole opens through the mask as well; a blind or buried one ends in the board.
    let (top, bottom) = if v.span.is_none() { (lay.board.0.min(a.top), lay.board.1.max(b.top + b.height)) } else { (a.top, b.top + b.height) };
    let x = o.x + v.x;
    p.rect_filled(Rect::from_min_max(pos2(x - 4.0, o.y + top), pos2(x + 4.0, o.y + bottom)), 0.0, c.page);
    for side in [-1.0, 1.0] {
        let wall = Rect::from_min_max(pos2(x + side * 4.0, o.y + a.top), pos2(x + side * 6.5, o.y + b.top + b.height));
        p.rect_filled(Rect::from_two_pos(wall.min, wall.max), 0.0, c.plating);
    }
}

/// A label that fits `width`, cut with an ellipsis when it does not.
fn galley(p: &Painter, text: &str, font: FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping { max_width: width, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    p.layout_job(job)
}

/// `lit` is the row whose labels take the accent colour.
fn paint_labels(p: &Painter, o: Vec2, lay: &Layout, stack: &[StackLayer], c: &Colors, mm: bool, lit: Option<usize>) {
    let font = FontId::proportional(lay.line - 3.0);
    let lit = |i: usize| (Some(i) == lit).then_some(c.accent);
    for (i, b) in lay.bands.iter().enumerate() {
        let Some(y) = b.label else { continue };
        let (mid, y) = (o.y + b.top + b.height / 2.0, o.y + y);
        let leader = Stroke::new(1.0, lit(i).unwrap_or(c.dim.gamma_multiply(0.6)));
        let name = galley(p, stack[i].shown(), font.clone(), lit(i).unwrap_or(c.ink), lay.names - PAD);
        p.galley(pos2(o.x + lay.names - name.size().x, y - name.size().y / 2.0), name, c.ink);
        p.line(vec![pos2(o.x + lay.names + 3.0, y), pos2(o.x + lay.body.0 - 9.0, y), pos2(o.x + lay.body.0 - 2.0, mid)], leader);
        let mut job = detail_job(stack, i, mm, &c.assumed, &font, lit(i).unwrap_or(c.dim), c.amber);
        job.wrap = egui::text::TextWrapping::truncate_at_width(lay.dim - DIM / 2.0 - lay.details + 1.0);
        if lay.detailed && !job.is_empty() {
            let text = p.layout_job(job);
            p.galley(pos2(o.x + lay.details, y - text.size().y / 2.0), text, c.dim);
            p.line(vec![pos2(o.x + lay.body.1 + 2.0, mid), pos2(o.x + lay.body.1 + 9.0, y), pos2(o.x + lay.details - 3.0, y)], leader);
        }
    }
}

/// The finished thickness as a dimension down the right side, its text turned to read upwards.
fn paint_dimension(p: &Painter, o: Vec2, lay: &Layout, c: &Colors, font: &FontId, finished: &str) {
    let (x, top, bottom) = (o.x + lay.dim, o.y + lay.board.0, o.y + lay.board.1);
    let pen = Stroke::new(1.0, c.dim);
    p.line_segment([pos2(x, top), pos2(x, bottom)], pen);
    for y in [top, bottom] {
        p.line_segment([pos2(x - 4.0, y), pos2(x + 4.0, y)], pen);
    }
    let g = p.layout_no_wrap(format!("{finished} finished"), font.clone(), c.ink);
    if g.size().x + 8.0 > bottom - top {
        return;
    }
    let at = pos2(x + 4.0, (top + bottom) / 2.0 + g.size().x / 2.0);
    p.add(egui::epaint::TextShape::new(at, g, c.ink).with_angle(-std::f32::consts::FRAC_PI_2));
}

/// Draw `lay` with its top left corner at `origin`. `hover` and `pick` are the stack rows the
/// pointer is on and the one clicked, here or in the table.
#[allow(clippy::too_many_arguments)]
pub fn paint(p: &Painter, origin: Pos2, lay: &Layout, stack: &[StackLayer], c: &Colors, mm: bool, finished: &str, hover: Option<usize>, pick: Option<usize>) {
    let o = origin.to_vec2();
    let font = FontId::proportional(lay.line - 3.0);
    let mut signal = 0;
    for i in 0..lay.bands.len().min(stack.len()) {
        paint_band(p, o, lay, stack, c, i, signal);
        signal += usize::from(stack[i].kind == StackKind::Signal);
    }
    for v in &lay.vias {
        paint_via(p, o, lay, c, v);
    }
    // A hairline round the board so pale bands show on a pale page.
    p.rect_stroke(Rect::from_min_max(pos2(lay.body.0, lay.board.0), pos2(lay.body.1, lay.board.1)).translate(o), 0.0, Stroke::new(1.0, c.dim.gamma_multiply(0.5)), egui::StrokeKind::Outside);
    let band_rect = |i: usize| lay.bands.get(i).map(|b| Rect::from_min_max(pos2(lay.body.0, b.top), pos2(lay.body.1, b.top + b.height.max(LINE))).translate(o));
    for (row, fill) in [(hover.filter(|h| Some(*h) != pick), c.hover), (pick, c.accent_soft)] {
        for r in row.map_or(vec![], |i| lay.label_rects(i)) {
            p.rect_filled(r.translate(o), 3.0, fill);
        }
    }
    paint_labels(p, o, lay, stack, c, mm, pick);
    if let Some(r) = hover.filter(|h| Some(*h) != pick).and_then(band_rect) {
        p.rect_stroke(r.expand(1.0), 0.0, Stroke::new(1.5, c.ink), egui::StrokeKind::Outside);
    }
    if let Some(r) = pick.and_then(band_rect) {
        p.rect_stroke(r.expand(1.0), 0.0, Stroke::new(2.0, c.accent), egui::StrokeKind::Outside);
    }
    paint_dimension(p, o, lay, c, &font, finished);
    let x = if lay.detailed { lay.body.0 } else { PAD };
    let g = galley(p, &note(lay), font, c.dim, lay.size.x - x);
    p.galley(pos2(o.x + x, o.y + lay.size.y - PAD - NOTE / 2.0 + 4.0 - g.size().y / 2.0), g, c.dim);
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_engine::Session;
    use egui::vec2;
    use serde_json::json;

    fn session(n: usize) -> Session {
        let mut s = coppercraft_engine::session();
        s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        if n > 16 {
            // The standard 1.6 mm is too thin for this many.
            s.run("pcb.stackup", json!({"board": 0, "thickness": "3.2mm"})).unwrap();
        }
        s.run("pcb.stackup", json!({"board": 0, "layers": n})).unwrap();
        s
    }

    /// A board with `n` copper layers, built by the commands the table runs.
    fn board(n: usize) -> pcb::Board {
        let mut s = session(n);
        s.project.boards.remove(0).into_inner()
    }

    fn lay(b: &pcb::Board, size: Vec2) -> Layout {
        layout(&b.stack.layers, &blind_spans(b), size, 14.0, 90.0, 110.0).expect("room for the drawing")
    }

    /// 2, 4, 16 and 32 layers: every row has a band, in the table's order, inside the drawing,
    /// and a row with a thickness is never thinner than the minimum.
    #[test]
    fn bands_follow_the_table_order_and_keep_a_minimum_height() {
        for n in [2, 4, 16, 32] {
            let b = board(n);
            let size = vec2(560.0, 640.0);
            let l = lay(&b, size);
            assert_eq!(l.bands.len(), b.stack.layers.len(), "{n} layers: one band per row");
            for (i, (band, row)) in l.bands.iter().zip(&b.stack.layers).enumerate() {
                assert!(band.top >= 0.0 && band.top + band.height <= size.y, "{n} layers: row {i} is inside the drawing");
                if i > 0 {
                    let prev = &l.bands[i - 1];
                    assert!((band.top - (prev.top + prev.height)).abs() < 0.01, "{n} layers: row {i} starts where row {} ends", i - 1);
                }
                if row.thickness > 0 {
                    assert!(band.height >= MIN_BAND - 0.01, "{n} layers: {} is {} px tall", row.name, band.height);
                    assert!(band.height <= MAX_BAND + 0.01);
                } else {
                    let want = if row.kind == StackKind::Overlay { SILK } else { LINE };
                    assert!((band.height - want).abs() < 0.01, "{n} layers: {} has no thickness, so it is a line", row.name);
                }
            }
        }
    }

    /// A thicker row never gets a shorter band than a thinner one.
    #[test]
    fn band_heights_follow_the_thickness() {
        let b = board(4);
        let l = lay(&b, vec2(560.0, 640.0));
        let rows: Vec<(Coord, f32)> = b.stack.layers.iter().zip(&l.bands).filter(|(r, _)| r.thickness > 0).map(|(r, band)| (r.thickness, band.height)).collect();
        for a in &rows {
            for z in &rows {
                assert!(a.0 <= z.0 || a.1 >= z.1 - 0.01, "{a:?} against {z:?}");
            }
        }
        let core = rows.iter().map(|r| r.1).fold(0.0, f32::max);
        let copper = rows.iter().map(|r| r.1).fold(f32::INFINITY, f32::min);
        assert!(core > copper * 2.0, "the core is plainly thicker than the copper");
    }

    /// Labels never overlap, from 2 to 32 layers and in a tall or a short window; the names that
    /// go first are paste, silkscreen and mask, and copper keeps its names longest.
    #[test]
    fn labels_never_overlap_and_the_small_ones_go_first() {
        for n in [2, 4, 16, 32] {
            for h in [260.0, 420.0, 640.0, 1100.0] {
                let b = board(n);
                let l = lay(&b, vec2(560.0, h));
                let ys: Vec<f32> = l.bands.iter().filter_map(|x| x.label).collect();
                assert!(!ys.is_empty(), "{n} layers at {h}: something is labelled");
                assert!(ys.windows(2).all(|w| w[1] - w[0] >= l.line - 0.01), "{n} layers at {h}: labels a line apart: {ys:?}");
                assert!(ys.iter().all(|y| *y - l.line / 2.0 >= -0.01 && *y + l.line / 2.0 <= h + 0.01), "{n} layers at {h}: labels inside the drawing");
                let rank = |k: StackKind| matches!(k, StackKind::Signal | StackKind::Plane);
                let dropped_copper = b.stack.layers.iter().zip(&l.bands).any(|(r, x)| rank(r.kind) && x.label.is_none());
                let kept_other = b.stack.layers.iter().zip(&l.bands).any(|(r, x)| !rank(r.kind) && x.label.is_some());
                assert!(!(dropped_copper && kept_other), "{n} layers at {h}: copper is dropped only after everything else");
            }
        }
        // With room for all of them, every row is labelled.
        let b = board(4);
        assert!(lay(&b, vec2(560.0, 640.0)).bands.iter().all(|x| x.label.is_some()));
        // 32 layers in a short window: the top and bottom layers still have their names.
        let b = board(32);
        let l = lay(&b, vec2(560.0, 260.0));
        let copper: Vec<usize> = (0..b.stack.layers.len()).filter(|i| is_copper(&b.stack.layers[*i])).collect();
        assert!(l.bands[copper[0]].label.is_some() && l.bands[copper[31]].label.is_some());
        assert!(l.bands.iter().filter(|x| x.label.is_some()).count() < 32);
    }

    /// Too narrow, too short or no stack: no drawing, so the table keeps the space.
    #[test]
    fn the_drawing_hides_when_there_is_no_room() {
        let b = board(4);
        let at = |w: f32, h: f32| layout(&b.stack.layers, &[], vec2(w, h), 14.0, 90.0, 110.0);
        assert!(at(560.0, 400.0).is_some_and(|l| l.detailed));
        // A 1440 px window with the side panels open leaves about this much.
        assert!(at(312.0, 400.0).is_some_and(|l| !l.detailed && l.body.1 < l.dim && l.dim < 312.0), "narrow: the bands stay and the details go");
        assert!(at(MIN_WIDTH - 1.0, 400.0).is_none());
        assert!(layout(&b.stack.layers, &[], vec2(260.0, 400.0), 14.0, 150.0, 110.0).is_none(), "the bands would be too narrow beside these names");
        assert!(at(560.0, 70.0).is_none());
        assert!(layout(&[], &[], vec2(560.0, 400.0), 14.0, 90.0, 110.0).is_none());
    }

    /// The through hole is always there and runs from the top copper to the bottom copper; blind
    /// and buried vias are drawn only for the spans the board's vias have.
    #[test]
    fn vias_are_the_ones_the_board_has() {
        let mut s = session(4);
        let rows = |b: &pcb::Board| -> Vec<usize> { (0..b.stack.layers.len()).filter(|i| is_copper(&b.stack.layers[*i])).collect() };
        let b = &s.project.boards[0];
        let l = lay(b, vec2(560.0, 500.0));
        assert_eq!(l.vias.len(), 1, "no blind vias on the board, so only the through hole");
        assert_eq!((l.vias[0].rows, l.vias[0].span), ((rows(b)[0], rows(b)[3]), None));
        assert_eq!(note(&l), "Not to scale. Plated through hole shown.");
        // A through via adds nothing; a via from the top to the second layer adds its span.
        s.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        assert_eq!(lay(&s.project.boards[0], vec2(560.0, 500.0)).vias.len(), 1);
        let v = s.run("pcb.place.via", json!({"board": 0, "at": ["8mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        s.run("pcb.tools.convert_via_style", json!({"board": 0, "items": [v["id"]], "from": "top", "to": 1})).unwrap();
        let b = &s.project.boards[0];
        assert_eq!(blind_spans(b), vec![(0, 1)]);
        let l = lay(b, vec2(560.0, 500.0));
        assert_eq!(l.vias.len(), 2);
        assert_eq!((l.vias[1].rows, l.vias[1].span), ((rows(b)[0], rows(b)[1]), Some((0, 1))));
        assert!(l.vias[1].x < l.vias[0].x && l.vias[1].x > (l.body.0 + l.body.1) / 2.0, "beside the through hole, clear of the tracks");
        assert_eq!(note(&l), "Not to scale. Through hole, and the board's blind and buried vias: L1-L2.");
    }

    /// The pointer finds the row of a band, of a thin line, and of a label beside the bands.
    #[test]
    fn a_point_finds_its_row() {
        let b = board(4);
        let l = lay(&b, vec2(560.0, 640.0));
        let x = (l.body.0 + l.body.1) / 2.0;
        for (i, band) in l.bands.iter().enumerate() {
            assert_eq!(l.row_at(pos2(x, band.top + band.height / 2.0)), Some(i), "the middle of row {i}");
            let y = band.label.expect("all labelled at this size");
            assert_eq!(l.row_at(pos2(l.names - 10.0, y)), Some(i), "the name of row {i}");
            assert_eq!(l.row_at(pos2(l.details + 10.0, y)), Some(i), "the detail of row {i}");
        }
        assert_eq!(l.row_at(pos2(-5.0, 100.0)), None);
        assert_eq!(l.row_at(pos2(x, 639.0)), None, "the note under the bands is no row");
    }

    #[test]
    fn details_give_thickness_weight_and_dk() {
        let row = |kind, thickness, dk| StackLayer { layer: None, name: "x".into(), kind, thickness, material: String::new(), dielectric_constant: dk, ply: None, altium: None };
        assert_eq!(detail(&row(StackKind::Signal, 35_000, None), true).join("|"), "1oz (0.035mm)||");
        assert_eq!(detail(&row(StackKind::Dielectric, 1_500_000, Some(4.5)), true).join("|"), "1.5mm|Dk 4.50|");
        assert_eq!(detail(&row(StackKind::Dielectric, 200_000, None), true).join("|"), "0.2mm||");
        assert_eq!(detail(&row(StackKind::SolderMask, 10_000, Some(3.8)), true).join("|"), "0.01mm||");
        assert_eq!(detail(&row(StackKind::Overlay, 0, None), true).join("|"), "||");
        let glass = StackLayer { material: "2 x 7628 prepreg".into(), ..row(StackKind::Dielectric, 400_000, Some(4.4)) };
        assert_eq!(detail(&glass, true).join("|"), "0.4mm|Dk 4.40|2 x 7628");
    }

    /// Mask and silkscreen are drawn in the fab's colours whether or not the stack lists them, in
    /// their places, and the rows still answer to the table's.
    #[test]
    fn mask_and_silkscreen_are_always_drawn() {
        let mut b = board(4);
        b.fab = Some(pcb::FabSpec { mask: "Matte black".into(), silk: "Yellow".into(), ..Default::default() });
        let kinds = |d: &Drawn| d.stack.layers.iter().map(|l| l.kind).filter(|k| *k != StackKind::Paste).collect::<Vec<_>>();
        let full = Drawn::new(&b, &b.stack);
        assert_eq!(full.stack.layers.len(), b.stack.layers.len() + 4, "the starter stack lists neither");
        b.stack = full.stack.clone();
        assert_eq!(Drawn::new(&b, &b.stack).stack, full.stack, "a stack that lists them gets no more");
        let listed = b.stack.clone();
        for gone in [vec![StackKind::SolderMask, StackKind::Overlay], vec![StackKind::SolderMask], vec![StackKind::Overlay]] {
            b.stack.layers = listed.layers.iter().filter(|l| !gone.contains(&l.kind)).cloned().collect();
            let d = Drawn::new(&b, &b.stack);
            assert_eq!(kinds(&d), kinds(&full), "without {gone:?}");
            assert_eq!(d.stack.thickness(), b.stack.thickness(), "the finished thickness counts the mask already");
            for (i, l) in b.stack.layers.iter().enumerate() {
                let at = d.drawn(i).unwrap();
                assert_eq!((d.own(at), &d.stack.layers[at].name), (Some(i), &l.name));
            }
            assert_eq!(d.rows.iter().filter(|r| r.is_none()).count(), 2 * gone.len());
            let says = |k| d.stack.layers.iter().filter(|l| l.kind == k).map(|l| detail(l, true)[2].clone()).collect::<Vec<_>>();
            assert_eq!((says(StackKind::SolderMask), says(StackKind::Overlay)), (vec!["Matte black".to_string(); 2], vec!["Yellow".to_string(); 2]));
        }
        b.fab = Some(pcb::FabSpec { silk: "None".into(), ..Default::default() });
        b.stack.layers.retain(|l| l.kind != StackKind::Overlay);
        assert!(!kinds(&Drawn::new(&b, &b.stack)).contains(&StackKind::Overlay), "a board without print shows none");
        b.stack.layers.clear();
        assert!(Drawn::new(&b, &b.stack).stack.layers.is_empty());
    }

    /// The light behind a row's labels stays off the bands, so it hides no copper.
    #[test]
    fn a_lit_row_keeps_its_bands_clear() {
        let b = board(4);
        for w in [560.0, 312.0] {
            let l = lay(&b, vec2(w, 640.0));
            for i in 0..l.bands.len() {
                let lit = l.label_rects(i);
                assert_eq!(lit.len(), 1 + usize::from(l.detailed));
                assert!(lit.iter().all(|r| r.width() > 0.0 && (r.right() < l.body.0 || r.left() > l.body.1)), "row {i} at {w}");
            }
        }
    }

    /// The word stands beside an assumed Dk only where others are published.
    #[test]
    fn assumed_values_are_marked() {
        let b = board(4);
        let s = &b.stack.layers;
        let one = Assumed::new(s, &[1]);
        assert_eq!(one.rows.iter().filter(|r| **r).count(), 1);
        let i = one.rows.iter().position(|r| *r).unwrap();
        assert_eq!((s[..i].iter().filter(|l| l.kind == StackKind::Dielectric).count(), one.word(s)), (1, " assumed"));
        assert_eq!(Assumed::new(s, &[0, 1, 2]).word(s), "");
        assert!(!Assumed::default().any());
    }
}
