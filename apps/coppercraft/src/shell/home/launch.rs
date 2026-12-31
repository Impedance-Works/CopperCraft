//! The first moments of Home: the logo draws itself in the middle of a dark window, the name
//! appears, and both go to their place at the top left while the page comes up. Any click or key
//! ends it. What's New is read over the finished page, which goes dark for it once that closes.
//! `COPPERCRAFT_HOME_AT=<seconds>` stops the clock there, for pictures of it.

use super::*;
use egui::Painter;
use egui::emath::easing::{cubic_in_out, cubic_out};

/// Seconds until the logo starts to its place, and until it is there.
pub(super) const DOCK: [f32; 2] = [1.38, 2.3];
/// When the page behind starts to show, and with it the film of the new board.
pub(super) const SHOWS: f32 = 1.4;
/// When the words and buttons start to come up.
const WORDS: f32 = 2.05;
/// The logo and the name in their place.
pub(super) const MARK: f32 = 44.0;
const NAME: Vec2 = vec2(151.0, 21.0);
/// Seconds the finished page takes to go dark.
const DIMS: f32 = 0.3;
const VEIL: Color32 = Color32::from_rgb(9, 12, 18);
/// The mark on its 96 by 96 tile: the C, and its two cuts.
const C: [(f32, f32); 10] = [(22.0, 4.0), (50.0, 4.0), (40.0, 20.0), (29.0, 20.0), (20.0, 32.0), (29.0, 44.0), (40.0, 44.0), (50.0, 60.0), (22.0, 60.0), (2.0, 32.0)];
const CUTS: [[(f32, f32); 4]; 2] = [[(54.0, 4.0), (72.0, 4.0), (62.0, 20.0), (44.0, 20.0)], [(44.0, 44.0), (62.0, 44.0), (72.0, 60.0), (54.0, 60.0)]];

pub(super) enum Launch {
    /// Everything is in its place.
    Over,
    /// Wanted, once Set Up is not over Home: dark until then.
    Wanted,
    /// Wanted, once What's New is closed: until then the page is there, behind it.
    Behind,
    /// The page has been going dark for it since this moment of the clock.
    Dims(f64),
    /// Since this moment of the clock.
    Since(f64),
}

impl Launch {
    /// What comes next at `now`, with Set Up or What's New over Home or not. A window that opens
    /// before the logo is in its place has it start again once that is closed.
    pub fn next(&self, now: f64, set_up: bool, reading: bool) -> Option<Self> {
        let unseen = match self {
            Self::Over => false,
            Self::Since(then) => now - then < f64::from(DOCK[1]),
            _ => true,
        };
        match self {
            _ if set_up => (unseen && !matches!(self, Self::Wanted)).then_some(Self::Wanted),
            _ if reading => (unseen && !matches!(self, Self::Behind)).then_some(Self::Behind),
            Self::Wanted => Some(Self::Since(now)),
            Self::Behind => Some(Self::Dims(now)),
            Self::Dims(since) if now - since >= f64::from(DIMS) => Some(Self::Since(now)),
            _ => None,
        }
    }

    /// Seconds into it, with the whole page there before and after it.
    pub fn age(&self, now: f64) -> f32 {
        match self {
            Self::Over | Self::Behind | Self::Dims(_) => f32::INFINITY,
            Self::Wanted => 0.0,
            Self::Since(then) => (now - then) as f32,
        }
    }

    /// Paint the page going dark.
    pub fn dim(&self, p: &Painter, area: Rect, now: f64) {
        if let Self::Dims(since) = self {
            p.rect_filled(area, 0.0, VEIL.gamma_multiply(during((now - since) as f32, 0.0, DIMS)));
            p.ctx().request_repaint();
        }
    }
}

/// How far something is that begins at `from` and takes `long`, from 0 to 1.
pub(super) fn during(age: f32, from: f32, long: f32) -> f32 {
    ((age - from) / long).clamp(0.0, 1.0)
}

/// How far up something of the page is, that comes `delay` after the first.
pub(super) fn risen(age: f32, delay: f32) -> f32 {
    cubic_out(during(age, WORDS + delay, 0.7))
}

/// The moment `COPPERCRAFT_HOME_AT` stops the clock at.
pub(super) fn stopped() -> Option<f64> {
    std::env::var("COPPERCRAFT_HOME_AT").ok()?.parse().ok()
}

pub(super) struct Brand {
    logo: TextureHandle,
    name: TextureHandle,
}

impl Brand {
    pub fn load(ctx: &egui::Context) -> Self {
        let logo = include_bytes!("../../../assets/brand/png/logo-256.png");
        Self { logo: crate::splash::texture(ctx, "home-logo", logo), name: crate::splash::texture(ctx, "home-name", crate::splash::NAME) }
    }

    /// The logo and the name `age` seconds in, over `area`, going to `place`.
    pub fn paint(&self, p: &Painter, area: Rect, place: Pos2, age: f32) {
        let whole = vec2(MARK + 13.0 + NAME.x, MARK);
        if age < DOCK[1] {
            p.rect_filled(area, 0.0, VEIL.gamma_multiply(1.0 - during(age, SHOWS, DOCK[1] - SHOWS)));
        }
        let docked = cubic_in_out(during(age, DOCK[0], DOCK[1] - DOCK[0]));
        let large = (area.width() * 0.7 / whole.x).min(3.3);
        let scale = egui::lerp(large..=1.0, docked);
        let at = (area.center() - whole * large / 2.0).lerp(place, docked);
        let tile = Rect::from_min_size(at, Vec2::splat(MARK * scale));
        let filled = during(age, 0.8, 0.45);
        if filled < 1.0 {
            let drawn = cubic_in_out(during(age, 0.0, 1.05));
            for shape in [&C[..], &CUTS[0], &CUTS[1]] {
                let point = |(x, y): &(f32, f32)| tile.min + vec2(x + 11.0, y + 16.0) * (tile.width() / 96.0);
                let line: Vec<Pos2> = shape.iter().chain(&shape[..1]).map(point).collect();
                p.line(trace::part(&line, drawn), Stroke::new(0.9 * scale, hero::ACCENT));
            }
        }
        p.image(self.logo.id(), tile, stage::WHOLE, Color32::WHITE.gamma_multiply(filled));
        let shown = cubic_out(during(age, 0.75, 0.5));
        let name = Rect::from_min_size(pos2(tile.right() + 13.0 * scale, tile.center().y - NAME.y * scale / 2.0), NAME * scale * vec2(shown, 1.0));
        p.image(self.name.id(), name, Rect::from_min_max(Pos2::ZERO, pos2(shown, 1.0)), hero::TEXT);
    }
}
