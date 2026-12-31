//! Drawing the model: schematic sheets and boards, with egui's painter. Colours follow the
//! conventions Altium users read at a glance (navy wires, red top copper, blue bottom).

mod palette;
mod par;
mod pick;
#[cfg(any(test, feature = "test-helpers"))]
mod scene;
mod thumb;
mod track_names;
mod words;
mod sheet_draw;
mod layers;
mod board_draw;
mod reuse;
mod find;

pub use palette::{ColorSet, DRAWN_BLUE, USER_COLORS, UserColors, on_board, palette};
#[cfg(any(test, feature = "test-helpers"))]
pub use scene::scene;
pub use pick::{BoardPickCache, Look, Nearby, Under, level_box, under};
pub use thumb::{SIZE as THUMB, thumb, thumb_of};
pub use words::{hovered_label, label_box, tailed_box, text_mark};
#[cfg(test)]
use sheet_draw::{laid_out, text_frame, underline};
use sheet_draw::{align, anchor, component, hsv, junction_colours, name_in, pin_line, shape, sheet_items, text};
pub use sheet_draw::{label_mark, label_marks, load_pictures, net_label, port, power_port, sheet_cached};
pub use sheet_draw::text_in;
use layers::{bottom_side, outer_copper, paint_order};
pub use layers::{board_layers, board_side, layer_color, layer_name, placed_kind, seen_kind};
pub use coppercraft_render::{board_extent, footprint_box, layer_of, outline_points};
use board_draw::{bounds, drill, owners, prim, primitives};
pub use board_draw::{board, board_cached};
pub mod budget;
#[cfg(any(test, feature = "test-helpers"))]
pub use find::pads;
pub use find::{anchors, board_item_box, board_selected, component_box, inside, kind_box, kind_outline, label_owner, no_erc, owners_box, pads_near, part_item, part_item_of, pick_sheet, pick_sheet_cached, pick_sheet_entry, pick_sheet_where, pick_sheet_where_cached, pick_sheet_where_with, sch_label_at, sch_labels_in, seg_dist, sheet_entry, sheet_entry_ref, sheet_item_box, sheet_item_box_cached, sheet_item_box_with_value, text_ring};

use coppercraft_engine::Sel;
use coppercraft_engine::commands::{self, Handle};
use coppercraft_model::flip::Flip;
use coppercraft_model::geom::{Coord, Point, Rect};
use coppercraft_model::geom::pt;
use coppercraft_model::outline as shape;
use coppercraft_model::sch_look as look;
use coppercraft_model::harness_look::{self, Mark};
use coppercraft_connect::harness_view;
use coppercraft_model::{Id, part_text, pcb, sch};
use coppercraft_render::sch_palette::*;
use egui::{Align2, Color32, FontId, Pos2, Shape, Stroke, pos2, vec2};

/// Layers and Display on a schematic: what the sheet shows. Exports and checks do not change.
pub static SHOW_NO_ERC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Parameter sets (differential pair and rule directives), blankets and compile masks.
pub static SHOW_DIRECTIVES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// View > Compile Mask and Show Differential Pair Identifiers, with the directives shown.
pub static SHOW_COMPILE_MASKS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub static SHOW_DIFF_PAIRS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// View > Show Parameters: the parameters written beside parts and directives. Designators and
/// comments stay.
pub static SHOW_PARAMETERS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub static SHOW_PIN_NUMBERS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub static SHOW_PIN_NAMES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Whether Layers and Display shows items of this kind. A hidden item is not drawn and cannot be
/// clicked or box-selected.
pub fn sch_shown(kind: &sch::Kind) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    match kind {
        sch::Kind::NoErc { .. } => SHOW_NO_ERC.load(Relaxed),
        sch::Kind::ParameterSet(p) if p.is_diff_pair() || coppercraft_model::param(&p.params, "DifferentialPair").is_some() => SHOW_DIRECTIVES.load(Relaxed) && SHOW_DIFF_PAIRS.load(Relaxed),
        sch::Kind::CompileMask { .. } => SHOW_DIRECTIVES.load(Relaxed) && SHOW_COMPILE_MASKS.load(Relaxed),
        sch::Kind::ParameterSet(_) | sch::Kind::Blanket(_) => SHOW_DIRECTIVES.load(Relaxed),
        _ => true,
    }
}

/// View > Show Hidden Pins: also draw the pins a symbol hides (power pins joined by name).
pub static SHOW_HIDDEN_PINS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether sheets are drawn in their nets' colours, for which they need the netlist.
pub fn net_colours() -> bool {
    [&SHOW_NET_COLORS, &NET_OVERRIDE].iter().any(|f| f.load(std::sync::atomic::Ordering::Relaxed))
}

/// View > Show Hidden Fields: also write a component's other parameters under it.
pub static SHOW_HIDDEN_FIELDS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// View > Show Net Colors: draw each wired net in its own colour.
pub static SHOW_NET_COLORS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Tools > Net Color Override (F5): wires of a named net take the colour given to that net.
pub static NET_OVERRIDE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The colours given to nets by name, as RGB.
pub static NET_COLOR_MAP: std::sync::Mutex<std::collections::BTreeMap<String, [u8; 3]>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Half the width of a No ERC cross.
const NO_ERC_R: Coord = 762_000;
/// A junction dot's radius: twice the wire's width across, small as Altium draws them.
pub use coppercraft_model::sch_look::JUNCTION_R;

/// Parse `#rrggbb`, `rrggbb` or a basic colour name.
pub fn parse_colour(s: &str) -> Option<[u8; 3]> {
    let t = s.trim().trim_start_matches('#');
    let named = match t.to_ascii_lowercase().as_str() {
        "red" => Some([220, 30, 30]),
        "green" => Some([20, 150, 40]),
        "blue" => Some([30, 70, 220]),
        "yellow" => Some([210, 180, 0]),
        "orange" => Some([240, 120, 0]),
        "purple" => Some([140, 40, 190]),
        "cyan" => Some([0, 170, 190]),
        "magenta" => Some([200, 30, 150]),
        "black" => Some([0, 0, 0]),
        "grey" | "gray" => Some([120, 120, 120]),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    coppercraft_model::sch_look::parse_hex6(t).map(|v| [(v >> 16) as u8, (v >> 8) as u8, v as u8])
}
/// View > Show Pad Numbers: the pad number inside each pad on the board.
pub static SHOW_PAD_NUMBERS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Layers and Display > View Options: net names inside pads, inside vias and along tracks.
/// View > Show Net Names turns all three on or off together.
pub static SHOW_PAD_NETS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub static SHOW_VIA_NETS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub static SHOW_TRACK_NETS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Layers and Display > 3D Bodies: each footprint body's outline on its mechanical layer.
pub static SHOW_BODIES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Held by a test that turns [`SHOW_BODIES`] off or counts on it being on.
#[cfg(any(test, feature = "test-helpers"))]
pub static BODIES_OFF: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Layers and Display > Special Strings: footprint strings such as `.Designator` and `.Comment`
/// drawn as their values; off shows the strings as typed.
pub static SHOW_SPECIAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn show_special() -> bool {
    SHOW_SPECIAL.load(std::sync::atomic::Ordering::Relaxed)
}

/// The object kinds of Layers and Display's Object Visibility, in its order.
pub const OBJECT_KINDS: [&str; 9] = ["Pads", "Vias", "Tracks", "Arcs", "Polygons", "Regions", "Fills", "Texts", "Dimensions"];
/// How opaque each of [`OBJECT_KINDS`] is drawn on the board, in percent.
pub static OPACITY: [std::sync::atomic::AtomicU8; 9] = [const { std::sync::atomic::AtomicU8::new(100) }; 9];

/// The slot of a primitive's kind in [`OBJECT_KINDS`].
pub fn object_kind(k: &pcb::Kind) -> usize {
    match k {
        pcb::Kind::Pad(_) => 0,
        pcb::Kind::Via(_) => 1,
        pcb::Kind::Track { .. } => 2,
        pcb::Kind::Arc { .. } => 3,
        pcb::Kind::Pour(_) => 4,
        pcb::Kind::Region { .. } => 5,
        pcb::Kind::Fill { .. } => 6,
        pcb::Kind::Text(_) => 7,
        pcb::Kind::Dimension(_) => 8,
    }
}

/// How opaque a primitive of kind `k` is drawn, 0 to 1.
pub fn opacity(k: &pcb::Kind) -> f32 {
    f32::from(OPACITY[object_kind(k)].load(std::sync::atomic::Ordering::Relaxed).min(100)) / 100.0
}

/// The net of each wire, label, power port and port on one sheet, from the project's netlist
/// (`coppercraft_connect::Netlist::items`), so wires are coloured by the same nets the Navigator lists,
/// Ctrl+click highlights and Net Color Override names.
pub struct SheetNets<'a> {
    pub items: &'a std::collections::BTreeMap<(usize, coppercraft_model::Id), String>,
    pub sheet: usize,
}

impl SheetNets<'_> {
    fn of(&self, id: coppercraft_model::Id) -> Option<&str> {
        self.items.get(&(self.sheet, id)).map(String::as_str)
    }
}

/// A colour per item index for wires: the colour Net Color Override gives the wire's net, else
/// with Show Net Colors a colour of its own for each net (the same on every sheet). Other items,
/// and wires on no net, get `None`.
fn net_colors(sheet: &sch::Sheet, nets: &SheetNets, auto: bool, over: &std::collections::BTreeMap<String, [u8; 3]>) -> Vec<Option<Color32>> {
    let colour = |name: &str| {
        if let Some([r, g, b]) = over.get(name) {
            return Some(Color32::from_rgb(*r, *g, *b));
        }
        let h = name.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
        auto.then(|| hsv((h % 360) as f32 / 360.0, 0.85, 0.65))
    };
    sheet.items.iter().map(|i| if matches!(i.kind, sch::Kind::Wire { .. }) { nets.of(i.id).and_then(colour) } else { None }).collect()
}

pub const NM_PER_MIL: f32 = 25_400.0;

/// Document (nm, Y up) to screen.
#[derive(Clone, Copy)]
pub struct Xf {
    /// Screen point of the view centre.
    pub screen: Pos2,
    /// Document point (mils) at the view centre.
    pub centre: Pos2,
    /// Pixels per mil.
    pub zoom: f32,
}

impl Xf {
    pub fn p(&self, q: Point) -> Pos2 {
        let (x, y) = (q.x as f32 / NM_PER_MIL, q.y as f32 / NM_PER_MIL);
        self.screen + vec2(x - self.centre.x, self.centre.y - y) * self.zoom
    }
    /// The view that draws everything moved by `delta`.
    fn shifted(&self, delta: Point) -> Xf {
        Xf { centre: self.centre - vec2(delta.x as f32 / NM_PER_MIL, delta.y as f32 / NM_PER_MIL), ..*self }
    }
    /// A length in nm to pixels.
    pub fn len(&self, l: Coord) -> f32 {
        l as f32 / NM_PER_MIL * self.zoom
    }
    /// A screen point back to the document (nm, Y up).
    pub fn world(&self, s: Pos2) -> Point {
        let m = self.centre + vec2(s.x - self.screen.x, self.screen.y - s.y) / self.zoom;
        Point { x: (m.x * NM_PER_MIL) as Coord, y: (m.y * NM_PER_MIL) as Coord }
    }
    fn stroke(&self, width: Coord, min: f32, c: Color32) -> Stroke {
        let extra = GLOW.get().map_or(0.0, |g| g.1);
        Stroke::new(self.len(width).max(min) + extra, c)
    }
}

thread_local! {
    /// While set, sheet objects draw in this colour with strokes this many pixels wider: the
    /// selection and hover highlight, which follows each object's own lines.
    static GLOW: std::cell::Cell<Option<(Color32, f32)>> = const { std::cell::Cell::new(None) };
}

pub fn rgb(hex: u32) -> Color32 {
    if let Some((c, _)) = GLOW.get() {
        return c;
    }
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// A light body fill: while highlighting, a faint wash of the highlight colour, so a selected
/// part's body tints instead of going solid.
fn fill_rgb(hex: u32) -> Color32 {
    match GLOW.get() {
        Some((c, _)) => Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), c.a() / 4),
        None => rgb(hex),
    }
}

/// How many pixels wider strokes are while drawing a highlight.
fn glow_px() -> f32 {
    GLOW.get().map_or(0.0, |g| g.1)
}

/// While drawing a highlight, mark the text in the box `of`: bluer letters alone hardly show.
fn glow_text(p: &egui::Painter, xf: &Xf, of: impl FnOnce() -> coppercraft_model::geom::Rect) {
    if let Some((c, _)) = GLOW.get() {
        text_mark(p, xf, of(), c);
    }
}

/// A grip on a selected item `id`, at `at`: point `index` of an item with point grips (a wire,
/// bus, signal harness, line, polyline, polygon, bezier or blanket), or edge or corner `index`
/// (in [`Handle::ALL`]) of a box such as a sheet symbol, or end `index` of a port.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grip {
    pub id: u64,
    pub index: usize,
    pub at: Point,
}

/// The points of an item that moves by its vertices: a wire, bus or harness, a line, polyline,
/// polygon or bezier, or a blanket that is not a plain rectangle.
pub fn vertex_points(kind: &sch::Kind) -> Option<std::borrow::Cow<'_, [Point]>> {
    match kind {
        sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } | sch::Kind::SignalHarness { points, .. } => Some(points.as_slice().into()),
        sch::Kind::Shape(sch::Shape::Line { a, b, .. }) => Some(vec![*a, *b].into()),
        sch::Kind::Shape(sch::Shape::Polyline { points, .. } | sch::Shape::Polygon { points, .. } | sch::Shape::Bezier { points, .. }) => Some(points.as_slice().into()),
        sch::Kind::Blanket(blanket) if !plain_rect(&blanket.points) => Some(blanket.points.as_slice().into()),
        _ => None,
    }
}

/// Whether `points` are the four corners of one level, upright rectangle.
fn plain_rect(points: &[Point]) -> bool {
    if points.len() != 4 {
        return false;
    }
    let r: Rect = points.iter().copied().collect();
    if r.width() <= 0 || r.height() <= 0 {
        return false;
    }
    let corners = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
    corners.iter().all(|c| points.contains(c))
}

/// The box of an item that has edge and corner grips: [`commands::frame`], except that a blanket
/// only has a box when its outline is one plain rectangle.
pub fn grip_frame(kind: &sch::Kind) -> Option<Rect> {
    match kind {
        sch::Kind::Blanket(blanket) if !plain_rect(&blanket.points) => None,
        _ => commands::frame(kind),
    }
}

/// The grips of the items `ids` on `sheet`: one at each point of an item with point grips, two
/// at the ends of a port, and on the corners and edges of a box, but not on top of an entry.
pub fn sheet_grips(sheet: &sch::Sheet, ids: &[u64]) -> Vec<Grip> {
    let mut out = vec![];
    for i in sheet.items.iter().filter(|i| ids.contains(&i.id.0)) {
        if let sch::Kind::Port(p) = &i.kind {
            let handles = if p.vertical { [Handle::Bottom, Handle::Top] } else { [Handle::Left, Handle::Right] };
            for (handle, at) in handles.into_iter().zip(coppercraft_connect::port_ends(p)) {
                if let Some(index) = Handle::ALL.iter().position(|(h, _)| *h == handle) {
                    out.push(Grip { id: i.id.0, index, at });
                }
            }
        } else if let Some(points) = vertex_points(&i.kind) {
            out.extend(points.iter().enumerate().map(|(index, at)| Grip { id: i.id.0, index, at: *at }));
        } else if let Some(r) = grip_frame(&i.kind) {
            let on = commands::edge_points(&i.kind);
            let spots = Handle::ALL.iter().enumerate().map(|(index, h)| Grip { id: i.id.0, index, at: h.0.at(r) });
            out.extend(spots.filter(|g| on.iter().all(|p| p.0 != g.at)));
        }
    }
    out
}

/// The grip of `ids` nearest `raw` within `tol` nanometres (a grip is [`GRIP_PX`] across).
pub fn grip_at(sheet: &sch::Sheet, ids: &[u64], raw: Point, tol: Coord) -> Option<Grip> {
    sheet_grips(sheet, ids).into_iter().filter(|g| g.at.distance(raw) <= tol as f64).min_by(|a, b| a.at.distance(raw).total_cmp(&b.at.distance(raw)))
}

/// A grip's size on screen, in points.
pub const GRIP_PX: f32 = 6.0;

/// Draw a grip: a white square, filled blue while the cursor is on it.
pub fn draw_grip(p: &egui::Painter, xf: &Xf, at: Point, hot: bool) {
    let r = egui::Rect::from_center_size(xf.p(at), vec2(GRIP_PX, GRIP_PX));
    let blue = Color32::from_rgb(0x00, 0x78, 0xD4);
    p.rect(r, 0.0, if hot { blue } else { Color32::WHITE }, Stroke::new(1.0, blue), egui::StrokeKind::Middle);
}

/// The SCH Filter's Mask: everything but the sheet objects `ids` fades behind a veil this opaque.
pub fn sheet_mask(p: &egui::Painter, xf: &Xf, cache: &SheetCache, sheet: &sch::Sheet, ids: &[u64], veil: u8) {
    p.rect_filled(p.clip_rect(), 0.0, Color32::from_rgba_unmultiplied(0xF0, 0xF0, 0xF0, veil));
    sheet_items(p, xf, cache, sheet, Some(ids));
}

/// The sheet objects `ids` drawn again in `color` (translucent) with strokes `widen` pixels
/// wider, over the sheet: the selection or hover highlight, shaped as each object is.
#[allow(clippy::too_many_arguments)]
pub fn sheet_glow(p: &egui::Painter, xf: &Xf, cache: &SheetCache, sheet: &sch::Sheet, ids: &[u64], color: Color32, widen: f32) {
    if ids.is_empty() {
        return;
    }
    GLOW.set(Some((color, widen)));
    sheet_items(p, xf, cache, sheet, Some(ids));
    GLOW.set(None);
}

struct CachedGalley {
    raster: std::sync::Arc<egui::Galley>,
    scaled: Option<(f32, std::sync::Arc<egui::Galley>)>,
}

type GalleyKey = (String, u32, u32, Color32);

thread_local! {
    /// Keep bucketed glyph layouts and at most one precise size per cached label.
    static GALLEYS: std::cell::RefCell<std::collections::HashMap<GalleyKey, CachedGalley>> = Default::default();
    /// A small label laid out once per pass, by window: each has its own layouts in egui. egui drops its own galleys whenever it rebuilds
    /// the glyph atlas (atlas full, new fonts, new text options), so a probe that comes back as a
    /// different galley means the kept ones point into a stale atlas too.
    static PROBES: std::cell::RefCell<std::collections::HashMap<egui::ViewportId, (u64, std::sync::Arc<egui::Galley>)>> = Default::default();
}

// ---- schematic


/// A sheet ready to draw: part text placed clear of its neighbours, junction dots, net colours and
/// a box per item for culling to the view. All of it looks across the whole sheet, so it is worked
/// out once per change ([`SheetCache::update`] with a new key) instead of on every frame.
#[derive(Default)]
pub struct SheetCache {
    key: Option<u64>,
    labels: Vec<Option<(sch::LabelPlace, Option<sch::LabelPlace>)>>,
    junctions: Vec<Point>,
    /// The lines under net labels on bare pins, by label id, worked out once per sheet.
    bare_pin_lines: std::collections::HashMap<Id, [Point; 2]>,
    colors: Option<Vec<Option<Color32>>>,
    junction_colours: std::collections::HashMap<Point, Color32>,
    /// Where each item draws, or `None` for one that is always drawn.
    boxes: Vec<Option<coppercraft_model::geom::Rect>>,
    /// The colour and signal directions of each harness connector.
    harness: std::collections::HashMap<Id, harness_view::Connector>,
    /// The parts the active variant gives other values, drawn in place of the items at those
    /// indexes, and the text it changes.
    built: std::collections::HashMap<usize, coppercraft_model::Shared<sch::Item>>,
    changed: Vec<coppercraft_model::geom::Rect>,
    /// Impedance values of the sheet's differential pair marks, by item id; looked up once per change.
    diff_pairs: std::collections::HashMap<u64, String>,
}

/// Bounds for primitives whose entire drawing stays close to their model geometry.
fn sheet_cull_box(item: &sch::Item) -> Option<coppercraft_model::geom::Rect> {
    match &item.kind {
        sch::Kind::Wire { .. } | sch::Kind::Bus { .. } | sch::Kind::BusEntry { .. }
        | sch::Kind::Junction { .. } | sch::Kind::NoErc { .. } => Some(sheet_item_box(item)),
        _ => None,
    }
}

fn diff_pair_key(project: &coppercraft_model::Project, sheet: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for b in &project.boards {
        b.id.0.hash(&mut h);
        for n in &b.nets {
            n.name.hash(&mut h);
        }
        for c in &b.classes {
            c.name.hash(&mut h);
            c.nets.hash(&mut h);
        }
        for p in &b.pairs {
            p.name.hash(&mut h);
            p.positive.hash(&mut h);
            p.negative.hash(&mut h);
        }
        for c in &b.pair_classes {
            c.name.hash(&mut h);
            c.pairs.hash(&mut h);
        }
        for p in &b.impedance {
            p.name.hash(&mut h);
            p.differential.hash(&mut h);
            p.target.to_bits().hash(&mut h);
        }
        for r in &b.rules {
            r.name().hash(&mut h);
            r.enabled().hash(&mut h);
            for (k, v) in r.props() {
                k.hash(&mut h);
                v.hash(&mut h);
            }
        }
    }
    if let Some(sh) = project.sheets.get(sheet) {
        for i in &sh.items {
            match &i.kind {
                sch::Kind::ParameterSet(p) if p.is_diff_pair() => {
                    p.name.hash(&mut h);
                    p.at.x.hash(&mut h);
                    p.at.y.hash(&mut h);
                    p.angle.to_bits().hash(&mut h);
                    for q in &p.params {
                        q.name.hash(&mut h);
                        q.value.hash(&mut h);
                    }
                }
                sch::Kind::Blanket(b) if b.is_diff_pair() => {
                    b.name.hash(&mut h);
                    for q in &b.points {
                        q.x.hash(&mut h);
                        q.y.hash(&mut h);
                    }
                    for q in &b.params {
                        q.name.hash(&mut h);
                        q.value.hash(&mut h);
                    }
                    if let Some((at, angle)) = b.tag {
                        at.x.hash(&mut h);
                        at.y.hash(&mut h);
                        angle.to_bits().hash(&mut h);
                    }
                }
                _ => {}
            }
        }
    }
    h.finish()
}

impl SheetCache {
    /// The impedance values of the sheet's differential pair marks, by item id.
    pub fn diff_pair_values(&self) -> &std::collections::HashMap<u64, String> {
        &self.diff_pairs
    }

    /// Rebuild for `sheet` unless `key` (anything that changes when the sheet does, such as the
    /// session's edit count), the net colour settings, the board's rules and the sheet's
    /// differential pair marks are the ones it was built for; says whether it rebuilt. With
    /// `built` it draws the sheet as the active variant builds it.
    pub fn update(
        &mut self, key: u64, project: &coppercraft_model::Project, index: usize,
        compiled: Option<&coppercraft_connect::Netlist>, built: Option<&coppercraft_connect::built::Built>,
    ) -> bool {
        use std::hash::{Hash, Hasher};
        let sheet = &project.sheets[index];
        let (auto, over_on) = (SHOW_NET_COLORS.load(std::sync::atomic::Ordering::Relaxed), NET_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed));
        let over = if over_on { NET_COLOR_MAP.lock().unwrap_or_else(|e| e.into_inner()).clone() } else { Default::default() };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (key, auto, over_on, &over, built.is_some(), diff_pair_key(project, index)).hash(&mut h);
        let key = h.finish();
        if self.key == Some(key) {
            return false;
        }
        self.key = Some(key);
        let drawn = built.and_then(|b| b.draw(index, sheet));
        let shown = drawn.as_ref().map_or(&**sheet, |d| &d.sheet);
        let room = sch::LabelRoom::new(shown);
        self.labels = shown.items.iter().map(|i| if let sch::Kind::Component(c) = &i.kind { Some(room.labels(c)) } else { None }).collect();
        self.junctions = sch::junction_points(sheet);
        self.bare_pin_lines = coppercraft_model::contact::bare_pin_lines(shown);
        self.colors = (auto || over_on).then(|| {
            let preview;
            let compiled = match compiled {
                Some(compiled) => compiled,
                None => {
                    preview = coppercraft_connect::netlist(project);
                    &preview
                }
            };
            net_colors(sheet, &SheetNets { items: &compiled.items, sheet: index }, auto, &over)
        });
        self.junction_colours = self.colors.as_deref().map_or_else(Default::default, |colors| {
            junction_colours(sheet, &self.junctions, colors)
        });
        self.boxes = sheet.items.iter().map(|i| sheet_cull_box(i)).collect();
        let any_marks = shown.items.iter().any(|i| matches!(&i.kind, sch::Kind::ParameterSet(p) if p.is_diff_pair()) || matches!(&i.kind, sch::Kind::Blanket(b) if b.is_diff_pair()));
        self.diff_pairs = if any_marks {
            let preview;
            let netlist = match compiled {
                Some(compiled) => compiled,
                None => {
                    preview = coppercraft_connect::netlist(project);
                    &preview
                }
            };
            coppercraft_connect::directives::diff_pair_values(project, netlist, index)
        } else {
            Default::default()
        };
        self.harness = harness_view::connectors(shown);
        (self.built, self.changed) = drawn.map(|d| (d.sheet.items.into_iter().enumerate().filter(|(k, i)| *i != sheet.items[*k]).collect(), d.changed)).unwrap_or_default();
        true
    }
}

/// Copied sheet objects drawn as they will land, for the paste tool: built once per clipboard,
/// then drawn each frame moved by the paste offset.
pub struct SheetGhost {
    sheet: sch::Sheet,
    cache: SheetCache,
}

impl SheetGhost {
    pub fn new(items: Vec<sch::Item>, font: sch::Font) -> Self {
        let sheet = sch::Sheet { items: items.into_iter().map(Into::into).collect(), system_font: font, ..Default::default() };
        let room = sch::LabelRoom::new(&sheet);
        let cache = SheetCache {
            labels: sheet.items.iter().map(|i| if let sch::Kind::Component(c) = &i.kind { Some(room.labels(c)) } else { None }).collect(),
            junctions: sch::junction_points(&sheet),
            bare_pin_lines: coppercraft_model::contact::bare_pin_lines(&sheet),
            boxes: vec![None; sheet.items.len()],
            harness: harness_view::connectors(&sheet),
            ..Default::default()
        };
        Self { sheet, cache }
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn len(&self) -> usize {
        self.sheet.items.len()
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn designators(&self) -> Vec<String> {
        self.sheet.items.iter().filter_map(|i| if let sch::Kind::Component(c) = &i.kind { Some(c.designator.clone()) } else { None }).collect()
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn items(&self) -> impl Iterator<Item = &sch::Item> {
        self.sheet.items.iter().map(|i| &**i)
    }

    /// Draw faintly, every object moved by `delta`: the view is shifted rather than the objects.
    pub fn draw(&self, p: &egui::Painter, xf: &Xf, delta: Point) {
        let xf = xf.shifted(delta);
        let mut p = p.clone();
        p.multiply_opacity(0.6);
        sheet_cached(&p, &xf, &self.cache, &self.sheet);
    }
}

/// Everything placed on a sheet, for Fit All Objects.
pub fn sheet_extent(sheet: &sch::Sheet) -> coppercraft_model::geom::Rect {
    let mut r = coppercraft_model::geom::Rect::EMPTY;
    for item in &sheet.items {
        match &item.kind {
            sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } | sch::Kind::SignalHarness { points, .. } => points.iter().for_each(|q| r.add(*q)),
            sch::Kind::HarnessConnector(c) => {
                r.add(c.at);
                r.add(c.at + coppercraft_model::geom::pt(c.size.x, -c.size.y));
            }
            sch::Kind::Component(c) => {
                r.add(c.placement.at);
                c.symbol.pins.iter().for_each(|p| r.add(c.placement.apply(p.hot())));
            }
            sch::Kind::NetLabel(l) => r.add(l.at),
            sch::Kind::PowerPort(p) => r.add(p.at),
            sch::Kind::Junction { at } | sch::Kind::NoErc { at, .. } => r.add(*at),
            sch::Kind::Port(p) => r.add(p.at),
            sch::Kind::SheetSymbol(s) => r.add(s.at),
            sch::Kind::Text(t) => r.add(t.at),
            sch::Kind::Shape(s) => r = r.union(s.bbox()),
            sch::Kind::TextFrame(f) => {
                let (lo, hi) = f.shown_box();
                r = r.union(coppercraft_model::geom::Rect::new(lo, hi));
            }
            sch::Kind::Image(sch::Image { a, b, .. }) | sch::Kind::CompileMask { a, b } => r = r.union(coppercraft_model::geom::Rect::new(*a, *b)),
            sch::Kind::ParameterSet(p) => r.add(p.at),
            sch::Kind::Blanket(b) => r = r.union(b.bbox()),
            _ => {}
        }
    }
    r
}

thread_local! {
    /// Textures of the project's pictures by hash; `None` for bytes that are not a PNG.
    static PICTURES: std::cell::RefCell<std::collections::HashMap<String, Option<egui::TextureHandle>>> = Default::default();
}

/// The port cross references of sheet `si`, worked out from the design when the sheet shows them.
pub fn port_xrefs(p: &egui::Painter, xf: &Xf, project: &coppercraft_model::Project, si: usize) {
    for x in coppercraft_connect::xref::port_xrefs(project, si) {
        text(p, xf, x.at, &x.text, look::TEXT_H, anchor(x.justify), 0.0, rgb(PORT_TEXT));
    }
}

/// Fill `ring`, which may be concave.
pub fn fill_ring(p: &egui::Painter, xf: &Xf, ring: &[Point], c: Color32) {
    let flat: Vec<f64> = ring.iter().flat_map(|q| [q.x as f64, q.y as f64]).collect();
    let tris = earcutr::earcut(&flat, &[], 2).unwrap_or_default();
    let vertices = ring.iter().map(|q| egui::epaint::Vertex { pos: xf.p(*q), uv: egui::epaint::WHITE_UV, color: c }).collect();
    p.add(Shape::mesh(egui::Mesh { indices: tris.into_iter().map(|i| i as u32).collect(), vertices, ..Default::default() }));
}

// ---- board

pub struct LayerLook {
    pub layer: pcb::Layer,
    pub color: Color32,
    pub visible: bool,
    /// How strongly the layer is drawn: less than 1 fades it.
    pub dim: f32,
}

impl LayerLook {
    pub fn new(layer: pcb::Layer, color: Color32, visible: bool) -> Self {
        Self { layer, color, visible, dim: 1.0 }
    }

    /// `color` as strong as `dim`: see-through, and opaque as it would look over `ground`. Tracks,
    /// pads and text take the second, so where two of them overlap (every corner of a track) the layer
    /// stays one even colour. A pour is one shape, so it can stay see-through and show the layers under it.
    fn dimmed(color: Color32, dim: f32, ground: Color32) -> (Color32, Color32) {
        let c = color.gamma_multiply(dim);
        let rest = |ground: u8| (f32::from(ground) * (1.0 - dim) * f32::from(color.a()) / 255.0).round() as u8;
        let [r, g, b] = [(c.r(), ground.r()), (c.g(), ground.g()), (c.b(), ground.b())].map(|(v, g)| v.saturating_add(rest(g)));
        (c, Color32::from_rgba_premultiplied(r, g, b, color.a()))
    }
}

impl BoardCache {
    /// Every layer something on the board is drawn on (after the last [`BoardCache::update`]).
    pub fn used_layers(&self) -> Vec<pcb::Layer> {
        self.layers.iter().map(|l| l.0).collect()
    }
}

/// Which copper of a through-hole pad shows while a layer is worked on: the bottom's from the bottom,
/// the inner layers' from one of those, else the top's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PadSide {
    #[default]
    Top,
    Mid,
    Bottom,
}

impl PadSide {
    pub fn of(b: &pcb::Board, active: Option<pcb::Layer>) -> Self {
        match (board_side(b, active), active) {
            (Some(true), _) => Self::Bottom,
            (None, Some(pcb::Layer::Copper(_) | pcb::Layer::Plane(_))) => Self::Mid,
            _ => Self::Top,
        }
    }

    /// `k`, and when it is a pad with another shape or size on this side, with that.
    pub fn see(self, k: &pcb::Kind) -> std::borrow::Cow<'_, pcb::Kind> {
        let pcb::Kind::Pad(pad) = k else { return std::borrow::Cow::Borrowed(k) };
        let own = match self {
            Self::Top => None,
            Self::Mid => pad.mid,
            Self::Bottom => pad.bottom,
        };
        own.map_or(std::borrow::Cow::Borrowed(k), |(shape, size)| std::borrow::Cow::Owned(pcb::Kind::Pad(pcb::Pad { shape, size, ..pad.clone() })))
    }
}

/// The closed line through `pts` (screen points), its corners kept to the line. At a corner
/// sharper than about 30 degrees the line ends and starts again (see [`pieces`]).
pub fn closed_line(pts: impl IntoIterator<Item = Pos2>, stroke: Stroke) -> Shape {
    let (mut runs, looped) = pieces(pts, true, SHARP);
    match runs.pop() {
        Some(ring) if looped && ring.len() > 1 => Shape::closed_line(ring, stroke),
        Some(_) if looped => Shape::Noop,
        last => Shape::Vec(runs.into_iter().chain(last).map(|r| Shape::line(r, stroke)).collect()),
    }
}

/// The cosine of a turn of about 150 degrees: past it a mitred corner runs well off its line.
const SHARP: f32 = -0.87;

/// The line through `pts` (screen points) in pieces, each ending where it turns further than the
/// angle with cosine `cut`: egui joins two edges in a point as long as they are sharp, so where a
/// line turns back on itself the join runs right across the window. Points too close to tell apart
/// are dropped, on a closed line the last against the first too. `true` with a closed line that
/// has no such corner: its one piece is the ring.
fn pieces(pts: impl IntoIterator<Item = Pos2>, closed: bool, cut: f32) -> (Vec<Vec<Pos2>>, bool) {
    const APART: f32 = 0.25;
    let mut line: Vec<Pos2> = vec![];
    for q in pts {
        if line.last().is_none_or(|l| l.distance(q) >= APART) {
            line.push(q);
        }
    }
    while closed && line.len() > 1 && line[0].distance(line[line.len() - 1]) < APART {
        line.pop();
    }
    let n = line.len();
    let turns = |i: usize| (line[i] - line[(i + n - 1) % n]).normalized().dot((line[(i + 1) % n] - line[i]).normalized()) < cut;
    let inner = if closed { 0..n } else { 1..n.saturating_sub(1) };
    let mut ends: Vec<usize> = inner.filter(|&i| turns(i)).collect();
    if n == 0 {
        return (vec![], closed);
    }
    if closed {
        let Some(&first) = ends.first() else { return (vec![line], true) };
        ends.push(first + n);
    } else {
        ends.insert(0, 0);
        ends.push(n - 1);
    }
    (ends.windows(2).map(|w| (w[0]..=w[1]).map(|i| line[i % n]).collect()).collect(), false)
}

/// The dashes of the line through `pts` (screen points) that `clip` shows. A line is as many dashes
/// longer as it is zoomed in, so one round the whole board has millions close up. They are counted
/// from the line's start, on screen or not, so they stay put on it while it is panned.
pub fn dashes(clip: egui::Rect, pts: &[Pos2], stroke: Stroke, dash: f32, gap: f32) -> Vec<Shape> {
    let clip = clip.expand(stroke.width);
    let (dash, period) = (f64::from(dash), f64::from(dash + gap));
    let (mut out, mut before) = (vec![], 0.0);
    for l in pts.windows(2) {
        let (a, along) = (l[0], l[1] - l[0]);
        let len = f64::from(along.x).hypot(f64::from(along.y));
        // How far along the line, as parts of it, it enters and leaves the view.
        let (mut from, mut to) = (0.0f64, 1.0f64);
        for (at, d, lo, hi) in [(a.x, along.x, clip.left(), clip.right()), (a.y, along.y, clip.top(), clip.bottom())] {
            let [at, d, lo, hi] = [at, d, lo, hi].map(f64::from);
            if d != 0.0 {
                let (s, t) = ((lo - at) / d, (hi - at) / d);
                (from, to) = (from.max(s.min(t)), to.min(s.max(t)));
            } else if at < lo || at > hi {
                to = -1.0;
            }
        }
        if len > 0.0 && from < to {
            let (from, to) = (before + from * len, before + to * len);
            let at = |s: f64| {
                let part = (s - before) / len;
                pos2((f64::from(a.x) + f64::from(along.x) * part) as f32, (f64::from(a.y) + f64::from(along.y) * part) as f32)
            };
            let mut start = (from / period).floor() * period;
            while start < to {
                let (s, e) = (start.max(from), (start + dash).min(to));
                if s < e {
                    out.push(Shape::line_segment([at(s), at(e)], stroke));
                }
                start += period;
            }
        }
        before += len;
    }
    out
}

type Prim = (pcb::Layer, pcb::Kind, Option<pcb::NetId>);
type Entry = rstar::primitives::GeomWithData<rstar::primitives::Rectangle<[i64; 2]>, usize>;

/// Board-space geometry tessellated once: a polygon's points with its triangles (pours, regions,
/// the board shape), or with no triangles a polyline (an arc).
#[derive(Default, PartialEq)]
pub struct Tess {
    pts: Vec<Point>,
    tris: Vec<u32>,
    /// A big fill cut into tiles ([`Tess::tiled`]), so a view draws only the tiles it shows.
    tiles: Vec<Tile>,
}

/// A patch of a fill: its bounds, and its own run of the points and of the triangles.
#[derive(PartialEq)]
struct Tile {
    bounds: coppercraft_model::geom::Rect,
    pts: std::ops::Range<usize>,
    tris: std::ops::Range<usize>,
}

impl Tess {
    fn polygons<'a>(polys: impl IntoIterator<Item = &'a coppercraft_model::geom::Polygon>) -> Tess {
        let mut t = Tess::default();
        for poly in polys {
            if poly.outline.len() < 3 {
                continue;
            }
            let rings = std::iter::once(&poly.outline).chain(&poly.holes);
            if rings.clone().map(Vec::len).sum::<usize>() <= coppercraft_3d::geo::FACE_REGION_VERTICES {
                t.add_polygon(rings.map(|ring| ring.iter().copied()));
            } else {
                use coppercraft_3d::geo;
                let mut contours = vec![];
                geo::polygon(&poly.outline, &poly.holes, &mut contours);
                geo::face_regions(&contours, |part| {
                    t.add_polygon(part.iter().map(|ring| ring.iter().map(|p| pt(p.x, p.y))));
                });
            }
        }
        t
    }

    fn add_polygon(&mut self, rings: impl IntoIterator<Item = impl Iterator<Item = Point>>) {
        let base = self.pts.len() as u32;
        let mut flat: Vec<f64> = vec![];
        let mut starts = vec![];
        for (i, ring) in rings.into_iter().enumerate() {
            if i > 0 {
                starts.push(flat.len() / 2);
            }
            for q in ring {
                flat.extend([q.x as f64, q.y as f64]);
                self.pts.push(q);
            }
        }
        self.tris.extend(earcutr::earcut(&flat, &starts, 2).unwrap_or_default().into_iter().map(|i| base + i as u32));
    }

    /// Points with no triangles: a polyline, or pairs of points that are separate lines.
    fn lines(pts: Vec<Point>) -> Tess {
        Tess { pts, ..Default::default() }
    }

    /// Triangles a tile holds: small enough that a close view skips most of a pour, big enough
    /// that the whole board is a few hundred tiles.
    const TILE: usize = 2048;

    /// The same triangles sorted into a grid of tiles, each with its own copy of its points. A
    /// pour covers the board, so without tiles every view would draw all of it.
    fn tiled(self) -> Tess {
        let count = self.tris.len() / 3;
        if count < 2 * Self::TILE {
            return self;
        }
        let all: coppercraft_model::geom::Rect = self.pts.iter().copied().collect();
        let side = ((count / Self::TILE) as f64).sqrt().ceil() as Coord;
        let cell = |i: usize| {
            let [a, b, c] = [0, 1, 2].map(|k| self.pts[self.tris[3 * i + k] as usize]);
            let along = |v: Coord, lo: Coord, hi: Coord| (v / 3 - lo) * side / (hi - lo + 1);
            along(a.y + b.y + c.y, all.min.y, all.max.y) * side + along(a.x + b.x + c.x, all.min.x, all.max.x)
        };
        let mut order: Vec<(Coord, usize)> = (0..count).map(|i| (cell(i), i)).collect();
        order.sort_unstable();
        let mut out = Tess::default();
        // Where each point went, which counts only when that is inside the tile being filled.
        let mut slot = vec![u32::MAX; self.pts.len()];
        for run in order.chunk_by(|a, b| a.0 == b.0) {
            let (first, tris) = (out.pts.len(), out.tris.len());
            for v in run.iter().flat_map(|&(_, i)| &self.tris[3 * i..3 * i + 3]).map(|&v| v as usize) {
                if slot[v] == u32::MAX || (slot[v] as usize) < first {
                    slot[v] = out.pts.len() as u32;
                    out.pts.push(self.pts[v]);
                }
                out.tris.push(slot[v]);
            }
            out.tiles.push(Tile { bounds: out.pts[first..].iter().copied().collect(), pts: first..out.pts.len(), tris: tris..out.tris.len() });
        }
        out
    }

    /// Add `other` with each of its points moved by `to`.
    fn add_moved(&mut self, other: &Tess, to: &dyn Fn(Point) -> Point) {
        let base = self.pts.len() as u32;
        self.pts.extend(other.pts.iter().map(|q| to(*q)));
        self.tris.extend(other.tris.iter().map(|i| base + i));
    }

    fn mesh(&self, xf: &Xf, c: Color32) -> Shape {
        self.mesh_at(xf, c, pt(0, 0))
    }

    fn mesh_at(&self, xf: &Xf, c: Color32, at: Point) -> Shape {
        let mut mesh = egui::Mesh::default();
        self.fill(&mut mesh, xf, c, at, None);
        Shape::mesh(mesh)
    }

    /// Add the triangles, moved by `at`, to `out`: all of them, or of a tiled fill only the tiles
    /// that meet `view` (board space).
    fn fill(&self, out: &mut egui::Mesh, xf: &Xf, c: Color32, at: Point, view: Option<&coppercraft_model::geom::Rect>) {
        let whole = [Tile { bounds: coppercraft_model::geom::Rect::EMPTY, pts: 0..self.pts.len(), tris: 0..self.tris.len() }];
        let tiles = if self.tiles.is_empty() { &whole[..] } else { &self.tiles[..] };
        for t in tiles.iter().filter(|t| self.tiles.is_empty() || view.is_none_or(|v| v.intersects(&t.bounds))) {
            let shift = (out.vertices.len() as u32).wrapping_sub(t.pts.start as u32);
            out.vertices.extend(self.pts[t.pts.clone()].iter().map(|q| egui::epaint::Vertex { pos: xf.p(at + *q), uv: egui::epaint::WHITE_UV, color: c }));
            out.indices.extend(self.tris[t.tris.clone()].iter().map(|i| i.wrapping_add(shift)));
        }
    }
}

/// A board ready to draw: its primitives in board space, footprints included, tessellated, in
/// an R-tree for culling to the view, and grouped by layer in paint order. Rebuild it when the
/// board changes ([`BoardCache::update`] with a new key); a frame then only touches what is on
/// screen.
#[derive(Default)]
pub struct BoardCache {
    key: Option<u64>,
    /// What this was built from: the board, and whether special strings were filled in.
    source: Option<(pcb::Board, bool)>,
    side: PadSide,
    prims: Vec<Prim>,
    owners: Vec<Owner>,
    tess: Vec<Option<Tess>>,
    /// The longer side of each primitive's bounds.
    across: Vec<Coord>,
    /// [`budget::load`] of all the primitives.
    load: usize,
    tree: rstar::RTree<Entry>,
    layers: Vec<(pcb::Layer, Vec<usize>)>,
    /// The board less its cutouts, and every edge of it: the outline's and the openings'.
    shape: Tess,
    edges: Vec<Vec<Point>>,
    shown: Vec<bool>,
    /// Where names on tracks and pads can go, by primitive.
    free: std::cell::RefCell<std::collections::HashMap<usize, track_names::Covers>>,
}

impl BoardCache {
    /// Rebuild for `b` unless this already [`fits`](Self::fits); says whether it rebuilt.
    pub fn update(&mut self, key: u64, b: &pcb::Board) -> bool {
        if self.fits(key, b) {
            return false;
        }
        *self = Self::build_from(std::mem::take(self), key, b);
        true
    }

    /// Whether this draws `b`: it was built with `key` (anything that changes when the board
    /// does, such as the session's edit count), or from a board equal to `b`, as after an edit to
    /// another document, and then it goes by the new key.
    pub fn fits(&mut self, key: u64, b: &pcb::Board) -> bool {
        if self.key != Some(key) && self.source.as_ref().is_some_and(|(from, special)| *special == show_special() && from == b) {
            self.key = Some(key);
        }
        self.key == Some(key)
    }

    /// The cache of `b`. Cutting its copper into triangles is most of the work and is spread
    /// over the cores; nothing here touches the window, so it can run on any thread.
    pub fn build(key: u64, b: &pcb::Board) -> Self {
        Self::build_from(Self::default(), key, b)
    }

    /// [`Self::build`], taking from `old` the triangles of what `b` draws as `old` did.
    fn build_from(mut old: Self, key: u64, b: &pcb::Board) -> Self {
        let special = show_special();
        if old.patch(b, special) {
            old.key = Some(key);
            return old;
        }
        let old = match old.source {
            Some((board, was)) if was == special && board.flip() == b.flip() => reuse::Old { board, prims: old.prims, tess: old.tess },
            _ => reuse::Old::default(),
        };
        let (prims, kept) = reuse::primitives(old, b, special);
        let mut cache = Self { key: Some(key), owners: owners(b, prims.len()), prims, source: Some((b.clone(), special)), ..Self::default() };
        cache.fill(b, kept);
        cache
    }

    fn fill(&mut self, b: &pcb::Board, kept: Vec<reuse::Kept>) {
        // Only what has no triangles yet is spread over the cores, so that a drag step, which
        // cuts next to nothing, starts no threads.
        let wanted: Vec<usize> = (0..kept.len()).filter(|&i| kept[i].is_none()).collect();
        let cut = par::map(&wanted, |&i| cut(&self.prims[i].1));
        self.tess = kept.into_iter().map(Option::flatten).collect();
        for (i, tess) in wanted.into_iter().zip(cut) {
            self.tess[i] = tess;
        }
        self.across = vec![0; self.prims.len()];
        self.load = self.prims.iter().zip(&self.tess).map(|((_, k, _), t)| budget::load(k, t.as_ref())).sum();
        let entries: Vec<Entry> = self
            .prims
            .iter()
            .zip(&self.tess)
            .enumerate()
            .filter_map(|(i, ((_, k, _), t))| {
                let (entry, across) = entry(i, k, t.as_ref())?;
                self.across[i] = across;
                Some(entry)
            })
            .collect();
        self.tree = rstar::RTree::bulk_load(entries);
        // Per layer, pours first and pads and vias last. Pad copper can then also cover
        // the labels on the ends of incoming tracks.
        self.layers.clear();
        for group in 0..3 {
            for (i, (l, k, _)) in self.prims.iter().enumerate() {
                if paint_group(k) != group {
                    continue;
                }
                match self.layers.iter_mut().find(|x| x.0 == *l) {
                    Some(x) => x.1.push(i),
                    None => self.layers.push((*l, vec![i])),
                }
            }
        }
        self.shape_up(b);
    }

    /// The board less its cutouts, and every edge of it.
    fn shape_up(&mut self, b: &pcb::Board) {
        let shape = coppercraft_render::board_shape(b);
        self.shape = Tess::polygons(&shape);
        self.edges = if self.shape.tris.is_empty() { vec![] } else { shape.into_iter().flat_map(|p| [vec![p.outline], p.holes].concat()).collect() };
    }
}

/// When a primitive is painted among those of its layer: pours first, pads and vias last.
fn paint_group(k: &pcb::Kind) -> u8 {
    match k {
        pcb::Kind::Pour(_) => 0,
        pcb::Kind::Pad(_) | pcb::Kind::Via(_) => 2,
        _ => 1,
    }
}

/// The triangles or lines of a primitive that is drawn with any.
fn cut(k: &pcb::Kind) -> Option<Tess> {
    match k {
        pcb::Kind::Arc { arc, .. } => Some(Tess::lines(arc.flatten(2_540))),
        pcb::Kind::Region { polygon, kind, .. } if coppercraft_render::is_copper_region(*kind) => Some(Tess::polygons([polygon]).tiled()),
        // A cutout or keepout keeps its hatch lines here, as pairs of points.
        pcb::Kind::Region { polygon, .. } => Some(Tess::lines(coppercraft_render::hatch(polygon))),
        pcb::Kind::Pour(p) => Some(Tess::polygons(&p.fill).tiled()),
        pcb::Kind::Text(t) if t.font.is_stroke() => Some(Tess::lines(coppercraft_gerber::font::board_text(t).into_iter().flat_map(|(a, b)| [a, b]).collect())),
        pcb::Kind::Text(t) => Some(Tess::polygons(&coppercraft_gerber::font::board_outline(t))),
        _ => None,
    }
}

/// Primitive `i` in the tree, and the longer side of its bounds; none for one with no size.
fn entry(i: usize, k: &pcb::Kind, t: Option<&Tess>) -> Option<(Entry, Coord)> {
    let r = bounds(k, t);
    (!r.is_empty()).then(|| (Entry::new(rstar::primitives::Rectangle::from_corners([r.min.x, r.min.y], [r.max.x, r.max.y]), i), r.width().max(r.height())))
}

impl BoardCache {
    /// The primitives whose bounds meet `view` (board space), in board order; also marks them
    /// in `shown` for the per-layer passes.
    fn cull(&mut self, view: coppercraft_model::geom::Rect) -> Vec<usize> {
        let env = rstar::AABB::from_corners([view.min.x, view.min.y], [view.max.x, view.max.y]);
        self.shown.clear();
        self.shown.resize(self.prims.len(), false);
        let mut out: Vec<usize> = self.tree.locate_in_envelope_intersecting(&env).map(|e| e.data).collect();
        out.sort_unstable();
        for &i in &out {
            self.shown[i] = true;
        }
        out
    }
}

/// Whose a drawn thing is: a free object's id and 0, or a component's id and its footprint item's.
pub type Owner = (u64, u64);

/// What stands out on a board, as Altium shows a highlighted net: a net, or some objects, are
/// drawn as they are and the `rest` this bright. A component's id with 0 stands for all of it.
#[derive(Clone, Copy)]
pub struct Lit<'a> {
    pub net: Option<pcb::NetId>,
    pub ids: Option<&'a std::collections::HashSet<Owner>>,
    pub rest: f32,
}

/// How bright the rest is while it is only dimmed.
pub const DIMMED: f32 = 0.22;

impl From<Option<pcb::NetId>> for Lit<'_> {
    fn from(net: Option<pcb::NetId>) -> Self {
        Lit { net, ids: None, rest: DIMMED }
    }
}

impl Lit<'_> {
    /// How bright an object on `net` is drawn.
    fn fade(&self, owner: Owner, net: Option<pcb::NetId>) -> f32 {
        let on = self.net.is_none() && self.ids.is_none()
            || self.net.is_some() && net == self.net
            || self.ids.is_some_and(|ids| ids.contains(&owner) || ids.contains(&(owner.0, 0)));
        if on { 1.0 } else { self.rest }
    }
}

/// The tallest pad number or net name inside a pad, in nm.
const PAD_TEXT_MAX: f64 = 500_000.0;

/// The box a board text covers, from the same strokes the Gerber plots (`board_text`), grown by
/// half the stroke width. Hit testing and selection use it, so they match what is drawn.
pub fn text_box(t: &pcb::Text) -> coppercraft_model::geom::Rect {
    let r: coppercraft_model::geom::Rect = coppercraft_gerber::font::board_text(t).into_iter().flat_map(|(a, b)| [a, b]).collect();
    if r.is_empty() { coppercraft_model::geom::Rect::new(t.at, t.at) } else { r }.inflate(t.stroke / 2 + 1)
}

/// Text that would read upside down, at an angle in (90, 270], turns 180 about its centre.
pub fn upright(angle: f64) -> f64 {
    let a = angle.rem_euclid(360.0);
    if a > 90.0 && a <= 270.0 { a - 180.0 } else { a }
}

/// Where [`prim`] draws: the shapes of a run of primitives, in order, with the fills that follow
/// one another gathered into one mesh. They go to the painter in groups ([`Sink::flush`]), and
/// egui tessellates each group on its own core, which on a big board is most of a frame.
struct Sink {
    shapes: Vec<Shape>,
    /// The fills since the last shape.
    mesh: egui::Mesh,
    clip: egui::Rect,
    metal: Color32,
    /// How strongly a pour covers what is under it ([`Palette::pour`]).
    pour: Option<f32>,
}


/// What the active variant changes.
pub const VARIANT: Color32 = Color32::from_rgb(0xF0, 0xA0, 0x20);

/// A pin's number beside its line from `a` (body end) to `b`, as a sheet and the symbol editor show it.
pub fn pin_number(p: &egui::Painter, xf: &Xf, pin: &sch::Pin, a: Point, b: Point, font: &sch::Font) {
    let h = pin.number_height(font);
    let n = look::pin_number(a, b, pin.number.chars().count(), h);
    text_in(p, xf, &font.face, n.at, &pin.number, h, align(n.anchor), n.angle, rgb(PIN));
}

/// A pin's name inside the body with overbars (`~RESET`), as Altium draws it.
fn pin_name(p: &egui::Painter, xf: &Xf, label: Option<sch::PinLabel>, pin: &sch::Pin, font: &sch::Font) {
    let Some(l) = label else { return };
    let size = pin.name_height(font);
    name_in(p, xf, &font.face, sch::LabelPlace { text: pin.name.clone(), at: l.at, anchor: l.anchor, size, angle: l.angle, flipped: false }, rgb(PIN));
}

/// A symbol drawn faintly where it would be placed, for the part tool. `editing` it, pin names show
/// before there is a body to put them in, which on a sheet they do not.
pub fn symbol_ghost(p: &egui::Painter, xf: &Xf, symbol: &sch::Symbol, pl: &coppercraft_model::geom::Placement, editing: bool) {
    let f = |q: Point| pl.apply(q);
    for (i, s) in symbol.shapes.iter().enumerate() {
        if !matches!(s, sch::Shape::Text(_)) {
            shape(p, xf, s, symbol.style(i), &f, pl.rotation, "");
        }
    }
    for pin in symbol.pins.iter().filter(|pin| !pin.hidden && pin.part <= 1) {
        pin_line(p, xf.p(f(pin.at)), xf.p(f(pin.hot())), xf.stroke(254_000, 1.0, rgb(PIN)));
        let label = if editing { sch::pin_name_label(pin, pl) } else { sch::pin_label(symbol, pin, pl) };
        pin_name(p, xf, label, pin, &sch::Font::default());
    }
}

/// The part being placed on a sheet, drawn as it will land: body, pins, designator and comment.
pub fn component_ghost(p: &egui::Painter, xf: &Xf, c: &sch::Component, pins: &sch::Font) {
    component(p, xf, c, sch::component_labels(c), pins);
}

/// A footprint at `pl`, drawn faintly, for the place tool.
pub fn footprint_ghost(p: &egui::Painter, xf: &Xf, fp: &pcb::Footprint, pl: &coppercraft_model::geom::Placement, designator: &str) {
    footprint_shapes(fp, pl, designator).draw(p, xf, Point::ZERO);
}

/// What [`footprint_ghost`] draws, to keep while the footprint is the same.
pub fn footprint_shapes(fp: &pcb::Footprint, pl: &coppercraft_model::geom::Placement, designator: &str) -> BoardGhost {
    let placement = coppercraft_model::geom::BoardPlacement { at: pl.at, rotation: pl.rotation, mirror: pl.mirror };
    let mut fp = fp.clone();
    coppercraft_parts::label::name_texts(&mut fp, designator, &placement.xf());
    let c = pcb::Component { part: Default::default(), id: coppercraft_model::Id(0), origin: None, designator: String::new(), placement, footprint: fp, params: vec![], unique_id: String::new(), locked: false };
    let b = pcb::Board { components: vec![c].into_iter().map(Into::into).collect(), ..Default::default() };
    BoardGhost::new(&b)
}

/// Copied board objects drawn as they will land, for the paste tool: built once per clipboard.
pub struct BoardGhost {
    prims: Vec<(pcb::Layer, pcb::Kind)>,
    copper: usize,
}

impl BoardGhost {
    pub fn new(b: &pcb::Board) -> Self {
        Self { prims: primitives(b, show_special()).into_iter().map(|(l, k, _)| (l, k)).collect(), copper: b.stack.copper_count().max(2) }
    }

    /// Draw faintly, every object moved by `delta`: the view is shifted rather than the objects.
    pub fn draw(&self, p: &egui::Painter, xf: &Xf, delta: Point) {
        let xf = xf.shifted(delta);
        let mut sink = Sink::new(p);
        for (l, k) in &self.prims {
            prim(&mut sink, &xf, k, None, layer_color(*l, self.copper), 0.6);
        }
        sink.flush(p);
    }
}

#[cfg(test)]
mod tests;
