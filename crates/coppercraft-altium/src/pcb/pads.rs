//! Pads6: six subrecords.
//!
//! 0: name (length byte + text), 1: unknown, 2: layer name text, 3: unknown,
//! 4: main geometry, 5: optional size-and-shape block for per layer sizes.
//!
//! Main subrecord: header (13), x, y, top size x/y, mid size x/y, bottom size x/y, hole size
//! (i32 each), top/mid/bottom shape (u8), rotation (f64 degrees), plated (u8), ...

use super::prim::{Primitive, f64_field, i32_field, prim_type};
use super::record::{rd_f64, rd_i32};

prim_type!(Pad, super::prim::kind::PAD, 4, Some(114));

/// Pad shapes as stored (the `top_shape`/`mid_shape`/`bottom_shape` bytes).
pub mod shape {
    pub const ROUND: u8 = 1;
    pub const RECT: u8 = 2;
    pub const OCTAGONAL: u8 = 3;
    pub const ROUNDED_RECT: u8 = 9;
}

/// Where the size-and-shape block has its removed pad flags.
const UNUSED: usize = 596;
/// Where it has how far the copper is from the pad's own place: 32 X, then 32 Y, from the top (id 1).
const OFFSETS: usize = 275;

impl Pad {
    i32_field!(x, set_x, 13);
    i32_field!(y, set_y, 17);
    i32_field!(top_size_x, set_top_size_x, 21);
    i32_field!(top_size_y, set_top_size_y, 25);
    i32_field!(mid_size_x, set_mid_size_x, 29);
    i32_field!(mid_size_y, set_mid_size_y, 33);
    i32_field!(bottom_size_x, set_bottom_size_x, 37);
    i32_field!(bottom_size_y, set_bottom_size_y, 41);
    i32_field!(hole, set_hole, 45);
    f64_field!(rotation, set_rotation, 52);

    pub fn top_shape(&self) -> u8 {
        self.main().get(49).copied().unwrap_or(0)
    }

    pub fn mid_shape(&self) -> u8 {
        self.main().get(50).copied().unwrap_or(0)
    }

    pub fn bottom_shape(&self) -> u8 {
        self.main().get(51).copied().unwrap_or(0)
    }

    pub fn set_shapes(&mut self, top: u8, mid: u8, bottom: u8) {
        self.patch(49, &[top, mid, bottom]);
    }

    /// How the pad's copper is given: 0 the same on every layer, 1 top, middle and bottom, 2 each
    /// layer its own (the size-and-shape block).
    pub fn stack_mode(&self) -> u8 {
        self.main().get(62).copied().unwrap_or(0)
    }

    /// The (mask, paste) expansions: the pad's own, or where the rules give them the ones Altium
    /// last worked out.
    pub fn expansions(&self) -> (i32, i32) {
        let m = self.main();
        if m.len() >= 94 { (rd_i32(m, 90), rd_i32(m, 86)) } else { (0, 0) }
    }

    pub fn plated(&self) -> bool {
        self.main().get(60).copied().unwrap_or(0) != 0
    }

    pub fn set_plated(&mut self, v: bool) {
        self.patch(60, &[u8::from(v)]);
    }

    /// Pad name (the designator pin, `1`, `A3`, ...).
    pub fn name(&self) -> String {
        let s = self.0.sub(0);
        let n = s.first().copied().unwrap_or(0) as usize;
        s.get(1..1 + n).map(|b| b.iter().map(|&c| c as char).collect()).unwrap_or_default()
    }

    pub fn set_name(&mut self, name: &str) {
        let mut v = vec![name.len().min(255) as u8];
        v.extend_from_slice(&name.as_bytes()[..name.len().min(255)]);
        self.0.replace_sub(0, &v);
    }

    /// Overwrite bytes of the size-and-shape block at `at`; false (nothing changed) when the pad
    /// has no block that long.
    pub fn patch_size_shape(&mut self, at: usize, bytes: &[u8]) -> bool {
        let s = self.0.sub_mut(5);
        let ok = s.len() >= at + bytes.len();
        if ok {
            s[at..at + bytes.len()].copy_from_slice(bytes);
        }
        ok
    }

    /// Mid layers (ids 2..=31) this pad has no shape on: Altium's "remove unused pad shapes". The
    /// size-and-shape block has a flag for each layer after the corner radii, from the top (id 1);
    /// a pad without the whole block has none.
    pub fn unused_layer_ids(&self) -> Vec<u8> {
        self.0.sub(5).get(UNUSED..UNUSED + 32).map_or_else(Vec::new, |f| (2..=31).filter(|id| f[*id as usize - 1] == 1).collect())
    }

    /// Set the mid layers (ids 2..=31) this pad has no shape on; other ids are ignored. False, with
    /// nothing changed, when flags would be set in a pad without the whole block.
    pub fn set_unused_layer_ids(&mut self, ids: &[u8]) -> bool {
        let flags: [u8; 30] = std::array::from_fn(|k| u8::from(ids.contains(&(k as u8 + 2))));
        self.patch_size_shape(UNUSED + 1, &flags) || !flags.contains(&1)
    }

    /// How far the copper of a pad without a hole is from the pad's own place ([`Self::x`],
    /// [`Self::y`]), turned as the pad is. None is an offset that no single place stands for:
    /// the pad has a hole, which stays where the pad is, or its layers differ.
    pub fn copper_offset(&self) -> Option<(i32, i32)> {
        let Some(b) = self.0.sub(5).get(OFFSETS..OFFSETS + 256) else { return Some((0, 0)) };
        let at = |id: usize| (rd_i32(b, 4 * (id - 1)), rd_i32(b, 128 + 4 * (id - 1)));
        let through = self.layer().id().is_none_or(|id| !(1..=32).contains(&id));
        let (x, y) = if through { at(1) } else { at(usize::from(self.layer().id().unwrap_or(1))) };
        if (self.hole() > 0 && (1..=32).any(|id| at(id) != (0, 0))) || (through && (2..=32).any(|id| at(id) != (x, y))) {
            return None;
        }
        let (sin, cos) = self.rotation().to_radians().sin_cos();
        let (x, y) = (f64::from(x), f64::from(y));
        Some(((x * cos - y * sin).round() as i32, (x * sin + y * cos).round() as i32))
    }

    /// The furthest the copper is from the pad's own place on any layer.
    pub fn furthest_offset(&self) -> f64 {
        let Some(b) = self.0.sub(5).get(OFFSETS..OFFSETS + 256) else { return 0.0 };
        (0..32).map(|k| f64::from(rd_i32(b, 4 * k)).hypot(f64::from(rd_i32(b, 128 + 4 * k)))).fold(0.0, f64::max)
    }

    /// Put the copper of a pad without a hole at (`x`, `y`), and the pad its offset away from there.
    /// An offset [`Self::copper_offset`] cannot give, as after a hole was added, is taken out.
    pub fn set_copper_at(&mut self, x: i32, y: i32) {
        let (dx, dy) = self.copper_offset().unwrap_or_else(|| {
            self.patch_size_shape(OFFSETS, &[0; 256]);
            (0, 0)
        });
        self.set_x(x - dx);
        self.set_y(y - dy);
    }

    /// Give every inner layer of a pad with a size for each layer (stack mode 2) the same `size`,
    /// `shape` and corner radius (percent, for a rounded rectangle). Mid-Layer 1 is the middle size
    /// of the main record, and the block's 29 are the layers after it.
    pub fn set_inner_layers(&mut self, (x, y): (i32, i32), shape: u8, radius: u8) {
        self.patch_size_shape(0, &x.to_le_bytes().repeat(29));
        self.patch_size_shape(116, &y.to_le_bytes().repeat(29));
        // The plain bytes hold a rounded rectangle as round; the 30 at 533 have the real shape.
        let plain = if shape == shape::ROUNDED_RECT { shape::ROUND } else { shape };
        self.patch_size_shape(232, &[plain; 29]);
        self.set_mid_size_x(x);
        self.set_mid_size_y(y);
        self.set_shapes(self.top_shape(), plain, self.bottom_shape());
        self.patch_size_shape(533, &[shape; 30]);
        self.patch_size_shape(565, &[radius; 30]);
    }

    /// Mid-Layer `m` (1..=30) of a pad with a size for each layer: its size, the plain shape code,
    /// the real shape code from the block (9 for a rounded rectangle), and its corner radius.
    /// None when `m` is out of range or the block is too short.
    pub fn inner_layer(&self, m: u8) -> Option<(i32, i32, u8, u8, u8)> {
        if !(1..=30).contains(&m) {
            return None;
        }
        let raw = self.0.sub(5);
        let s = self.size_and_shape()?;
        let (x, y, code) = if m == 1 {
            (self.mid_size_x(), self.mid_size_y(), self.mid_shape())
        } else {
            let k = usize::from(m - 2);
            (s.size_x(k), s.size_y(k), s.shape(k))
        };
        let slot = usize::from(m);
        let real = raw.get(532 + slot).copied().unwrap_or(0);
        let radius = raw.get(564 + slot).copied().unwrap_or(0);
        Some((x, y, code, real, radius))
    }

    /// Set Mid-Layer `m` (1..=30) of a pad with a size for each layer: its size, Altium shape code
    /// (9 for a rounded rectangle) and corner radius. False when the block has no room for it.
    pub fn set_inner_layer(&mut self, m: u8, (x, y): (i32, i32), shape: u8, radius: u8) -> bool {
        if !(1..=30).contains(&m) {
            return false;
        }
        let plain = if shape == shape::ROUNDED_RECT { shape::ROUND } else { shape };
        let mut ok = true;
        if m == 1 {
            self.set_mid_size_x(x);
            self.set_mid_size_y(y);
            self.set_shapes(self.top_shape(), plain, self.bottom_shape());
        } else {
            let k = usize::from(m - 2);
            ok &= self.patch_size_shape(4 * k, &x.to_le_bytes());
            ok &= self.patch_size_shape(116 + 4 * k, &y.to_le_bytes());
            ok &= self.patch_size_shape(232 + k, &[plain]);
        }
        let slot = usize::from(m);
        ok &= self.patch_size_shape(532 + slot, &[shape]);
        ok &= self.patch_size_shape(564 + slot, &[radius]);
        ok
    }

    /// How far the slot is turned from the pad's X axis, 0 up to 180 degrees, when the hole is a
    /// slot (longer than it is wide).
    pub fn slot_angle(&self) -> Option<f64> {
        let s = self.size_and_shape()?;
        (s.hole_shape() == 2 && s.slot_size() > self.hole()).then(|| s.slot_rotation().rem_euclid(180.0))
    }

    /// Whether the slot runs along the pad's Y axis. The model's slots run along X, so such a
    /// pad is read turned a quarter with its sizes swapped, and written back the same way.
    pub fn slot_along_y(&self) -> bool {
        self.slot_angle() == Some(90.0)
    }

    /// The optional size-and-shape block (per layer sizes, hole shape, slot).
    pub fn size_and_shape(&self) -> Option<PadSizeShape<'_>> {
        let s = self.0.sub(5);
        (s.len() >= PadSizeShape::MIN_LEN).then_some(PadSizeShape(s))
    }
}

/// Read only view of the pad size-and-shape subrecord: 29 per layer x sizes, 29 y sizes,
/// 29 shapes, hole shape, slot size and rotation.
pub struct PadSizeShape<'a>(&'a [u8]);

impl PadSizeShape<'_> {
    pub const MIN_LEN: usize = 275;

    pub fn size_x(&self, layer_slot: usize) -> i32 {
        rd_i32(self.0, layer_slot.min(28) * 4)
    }

    pub fn size_y(&self, layer_slot: usize) -> i32 {
        rd_i32(self.0, 116 + layer_slot.min(28) * 4)
    }

    pub fn shape(&self, layer_slot: usize) -> u8 {
        self.0[232 + layer_slot.min(28)]
    }

    /// 0 round, 1 square, 2 slot (as Altium stores it).
    pub fn hole_shape(&self) -> u8 {
        self.0[262]
    }

    pub fn slot_size(&self) -> i32 {
        rd_i32(self.0, 263)
    }

    pub fn slot_rotation(&self) -> f64 {
        rd_f64(self.0, 267)
    }
}
