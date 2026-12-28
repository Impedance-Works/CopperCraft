//! The colour sets of the board editor: what each layer, the board, its workspace and the marks on
//! it are drawn in. A set changes the screen only, never a design file, an export or the 3D view.

use super::rgb;
use coppercraft_model::pcb;
use egui::Color32;

mod sets;

/// The colour sets a user can choose from (Layers and Display, or Preferences > Layer Colors).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ColorSet {
    #[default]
    Classic,
    CopperTeal,
    MintPlum,
    Daylight,
}

impl ColorSet {
    pub const ALL: [Self; 4] = [Self::Classic, Self::CopperTeal, Self::MintPlum, Self::Daylight];

    /// As the preferences file has it.
    pub fn id(self) -> &'static str {
        ["classic", "copper_teal", "mint_plum", "daylight"][self as usize]
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.id() == id)
    }

    pub fn title(self) -> &'static str {
        ["Classic", "Copper and Teal", "Mint and Plum", "Daylight"][self as usize]
    }

    pub fn palette(self) -> &'static Palette {
        [&sets::CLASSIC, &sets::COPPER_TEAL, &sets::MINT_PLUM, &sets::DAYLIGHT][self as usize]
    }
}

/// What drawing takes from the user's preferences, which the app keeps. Unset: no colour of the
/// user's own, and the Classic set.
pub struct UserColors {
    /// The colour the user gave the layer of this name, as 0xRRGGBB.
    pub layer_color: fn(&dyn Fn() -> String) -> Option<u32>,
    pub board_colors: fn() -> ColorSet,
}

pub static USER_COLORS: std::sync::OnceLock<UserColors> = std::sync::OnceLock::new();

/// The blue of a picked symbol or sheet entry: what is drawn on a sheet never takes the accent.
pub const DRAWN_BLUE: Color32 = Color32::from_rgb(0x3A, 0x88, 0xEE);

/// The colours of the set in use.
pub fn palette() -> &'static Palette {
    crate::USER_COLORS.get().map_or_else(ColorSet::default, |user| (user.board_colors)()).palette()
}

/// A colour of a mark, a tool or its words that was picked for a dark board, as the board in use
/// can show it: as it is on a dark one, dark enough to read on a light one.
pub fn on_board(c: Color32) -> Color32 {
    palette().ink(c)
}

/// What each layer is drawn in, as 0xRRGGBB. The tables go round when a board has more layers.
struct LayerColors {
    /// Top and bottom.
    outer: [u32; 2],
    mid: &'static [u32],
    plane: &'static [u32],
    mech: &'static [u32],
    /// Top and bottom of each.
    overlay: [u32; 2],
    paste: [u32; 2],
    solder: [u32; 2],
    keep_out: u32,
    drill_guide: u32,
    drill_drawing: u32,
    /// Vias and the pads that go through the board too.
    multi: u32,
}

/// The marks a design rule check leaves, each with its own ink.
pub struct MarkColors {
    rule: u32,
    thermal: u32,
    open: u32,
    ground: u32,
}

pub struct Palette {
    workspace: u32,
    /// The grid's fine and coarse lines on the workspace.
    grid: [u32; 2],
    board: u32,
    edge: u32,
    hole: u32,
    /// Under a dimmed layer, and under the far side's overlay, paste and mask.
    dimmed: [u32; 2],
    /// How strongly the poured copper of the layer worked on, and of any other, covers what is under
    /// it. None: opaque, and darker than the layer's tracks.
    pour: Option<[f32; 2]>,
    selected: u32,
    unrouted: u32,
    marks: MarkColors,
    layers: LayerColors,
}

impl Palette {
    pub fn workspace(&self) -> Color32 {
        rgb(self.workspace)
    }

    pub fn grid(&self) -> [Color32; 2] {
        self.grid.map(rgb)
    }

    pub fn board(&self) -> Color32 {
        rgb(self.board)
    }

    pub fn edge(&self) -> Color32 {
        rgb(self.edge)
    }

    pub fn hole(&self) -> Color32 {
        rgb(self.hole)
    }

    /// Vias and through pads.
    pub fn metal(&self) -> Color32 {
        rgb(self.layers.multi)
    }

    pub fn selected(&self) -> Color32 {
        rgb(self.selected)
    }

    pub(super) fn selected_fill(&self, alpha: u8) -> Color32 {
        let [r, g, b, _] = self.selected().to_array();
        Color32::from_rgba_unmultiplied(r, g, b, alpha)
    }

    pub fn unrouted(&self) -> Color32 {
        rgb(self.unrouted)
    }

    pub(super) fn dim_ground(&self, far: bool) -> Color32 {
        rgb(self.dimmed[usize::from(far)])
    }

    pub(super) fn pour(&self, working: bool) -> Option<f32> {
        self.pour.map(|p| p[usize::from(!working)])
    }

    pub fn rule_mark(&self) -> Color32 {
        rgb(self.marks.rule)
    }

    pub fn thermal_mark(&self) -> Color32 {
        rgb(self.marks.thermal)
    }

    pub fn open_mark(&self) -> Color32 {
        rgb(self.marks.open)
    }

    pub fn mark_ground(&self) -> Color32 {
        rgb(self.marks.ground)
    }

    /// The outline of a selection is wider on a light board, where one pixel is lost against copper.
    pub(super) fn outline(&self, width: f32) -> f32 {
        if luminance(self.board()) < 0.2 { width } else { width * 2.0 }
    }

    fn is_classic(&self) -> bool {
        std::ptr::eq(self, &sets::CLASSIC)
    }

    /// `classic` in the Classic set, where some small things have a shade of their own, else `color`.
    pub fn or_classic(&self, color: Color32, classic: Color32) -> Color32 {
        if self.is_classic() { classic } else { color }
    }

    /// Under a small picture of a footprint, `classic` in the Classic set.
    pub fn picture_ground(&self, classic: Color32) -> Color32 {
        self.or_classic(self.board(), classic)
    }

    /// Words written on copper of colour `copper`.
    pub fn words_on(&self, copper: Color32) -> Color32 {
        let light = rgb(0xF0F0F0);
        if self.is_classic() || contrast(light, copper) >= contrast(DARK_INK, copper) { light } else { DARK_INK }
    }

    /// See [`on_board`].
    pub fn ink(&self, c: Color32) -> Color32 {
        const READS: f32 = 4.5;
        let board = self.board();
        if luminance(board) < 0.2 || contrast(c, board) >= READS {
            return c;
        }
        let [r, g, b, a] = c.to_srgba_unmultiplied();
        // Greys turn round, so what was brightest stands out most; colours keep their hue.
        let out = if r.max(g).max(b) - r.min(g).min(b) < 12 {
            Color32::from_gray(255 - r.max(0x90))
        } else {
            (1..=50).map(|n| Color32::from_rgb(r, g, b).lerp_to_gamma(Color32::BLACK, n as f32 / 50.0)).find(|d| contrast(*d, board) >= READS).unwrap_or(Color32::BLACK)
        };
        Color32::from_rgba_unmultiplied(out.r(), out.g(), out.b(), a)
    }

    /// The colour of layer `l`. Copper `n` between top and bottom is Mid-Layer `n`.
    pub fn layer(&self, l: pcb::Layer, copper: usize) -> Color32 {
        use pcb::Layer::*;
        let of = &self.layers;
        let pick = |t: &[u32], n: u8| t[(n.max(1) as usize - 1) % t.len()];
        rgb(match l {
            Copper(0) => of.outer[0],
            Copper(n) if n as usize + 1 >= copper => of.outer[1],
            Copper(n) => pick(of.mid, n),
            Plane(n) => pick(of.plane, n + 1),
            Mechanical(n) => pick(of.mech, n),
            TopOverlay => of.overlay[0],
            BottomOverlay => of.overlay[1],
            TopPaste => of.paste[0],
            BottomPaste => of.paste[1],
            TopSolder => of.solder[0],
            BottomSolder => of.solder[1],
            KeepOut => of.keep_out,
            DrillGuide => of.drill_guide,
            DrillDrawing => of.drill_drawing,
            MultiLayer => of.multi,
        })
    }
}

const DARK_INK: Color32 = Color32::from_rgb(0x14, 0x17, 0x1C);

/// How bright `c` is to the eye, 0 to 1, taken as opaque.
fn luminance(c: Color32) -> f32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied().map(egui::ecolor::linear_f32_from_gamma_u8);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The contrast ratio of two colours, 1 to 21.
fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests;
