//! Binary primitive records (Tracks6, Arcs6, Vias6, Pads6, Fills6, Texts6, Regions6,
//! ComponentBodies6, ...). Each record is one type byte followed by length prefixed
//! subrecords (`u32 length`, data). Most types have one subrecord, texts two, pads six.
//!
//! Typed views wrap a [`Prim`] that owns the exact bytes. Getters read fields at fixed offsets
//! of the main subrecord; setters patch those bytes in place, so an edited record re-encodes with
//! every other byte (including parts we do not understand) untouched.

use super::layer::Layer;
use super::record::{Record, idx, rd_u16, rd_u32, unidx, wr};

/// Primitive record type bytes.
pub mod kind {
    pub const ARC: u8 = 1;
    pub const PAD: u8 = 2;
    pub const VIA: u8 = 3;
    pub const TRACK: u8 = 4;
    pub const TEXT: u8 = 5;
    pub const FILL: u8 = 6;
    pub const REGION: u8 = 11;
    pub const BODY: u8 = 12;
}

/// Number of subrecords following the type byte.
fn sub_count(ty: u8) -> usize {
    match ty {
        kind::PAD => 6,
        kind::TEXT => 2,
        _ => 1,
    }
}

/// A raw primitive: type byte plus subrecords.
#[derive(Debug, Clone, PartialEq)]
pub struct Prim {
    raw: Vec<u8>,
}

impl Record for Prim {
    fn frame(data: &[u8]) -> Option<usize> {
        let ty = *data.first()?;
        if ty == 0 || ty > 0x20 {
            return None;
        }
        let mut p = 1;
        for _ in 0..sub_count(ty) {
            if p + 4 > data.len() {
                return None;
            }
            p += 4 + rd_u32(data, p) as usize;
            if p > data.len() {
                return None;
            }
        }
        Some(p)
    }

    fn from_raw(raw: Vec<u8>) -> Self {
        Prim { raw }
    }

    fn raw(&self) -> &[u8] {
        &self.raw
    }
}

impl Prim {
    pub fn kind(&self) -> u8 {
        self.raw[0]
    }

    pub fn sub_count(&self) -> usize {
        sub_count(self.kind())
    }

    /// Byte range of the data of subrecord `i` (after its length prefix).
    fn range(&self, i: usize) -> Option<(usize, usize)> {
        let mut p = 1;
        for k in 0..=i {
            let n = rd_u32(&self.raw, p) as usize;
            if p + 4 + n > self.raw.len() {
                return None;
            }
            if k == i {
                return Some((p + 4, p + 4 + n));
            }
            p += 4 + n;
        }
        None
    }

    /// Data of subrecord `i`.
    pub fn sub(&self, i: usize) -> &[u8] {
        self.range(i).map_or(&[][..], |(s, e)| &self.raw[s..e])
    }

    pub fn sub_mut(&mut self, i: usize) -> &mut [u8] {
        match self.range(i) {
            Some((s, e)) => &mut self.raw[s..e],
            None => &mut [],
        }
    }

    /// Replace subrecord `i` with `data`, fixing its length prefix.
    pub fn replace_sub(&mut self, i: usize, data: &[u8]) {
        if let Some((s, e)) = self.range(i) {
            self.raw.splice(s..e, data.iter().copied());
            self.raw[s - 4..s].copy_from_slice(&(data.len() as u32).to_le_bytes());
        }
    }
}

/// Common header of the main subrecord: layer u8, flags u16, net u16, polygon u16,
/// component u16, 4 unknown bytes. Offsets are relative to the main subrecord.
pub trait Primitive: Sized {
    const KIND: u8;
    /// Index of the subrecord holding the header and geometry.
    const MAIN: usize = 0;
    /// Where the main subrecord has the layer's V7 id, which is the one Altium goes by. Regions and
    /// bodies have `V7_LAYER` in their properties instead.
    const V7_ID: Option<usize> = None;
    /// Where the main subrecord has the number of the union it is in.
    const UNION: Option<usize> = match Self::KIND {
        kind::TRACK => Some(36),
        kind::ARC => Some(48),
        _ => None,
    };
    fn prim(&self) -> &Prim;
    fn prim_mut(&mut self) -> &mut Prim;

    fn main(&self) -> &[u8] {
        self.prim().sub(Self::MAIN)
    }

    fn patch(&mut self, at: usize, bytes: &[u8]) {
        wr(self.prim_mut().sub_mut(Self::MAIN), at, bytes);
    }

    fn layer_id(&self) -> u8 {
        self.main().first().copied().unwrap_or(0)
    }

    /// The layer. Mechanical 17 to 32 have the byte of 16, and only their V7 id tells them apart.
    fn layer(&self) -> Layer {
        let l = Layer::from_id(self.layer_id());
        let full = || Self::V7_ID.filter(|at| at + 4 <= self.main().len()).map(|at| Layer::from_v7_id(rd_u32(self.main(), at)));
        if l == Layer::Mechanical(16) && let Some(high @ Layer::Mechanical(17..)) = full() { high } else { l }
    }

    /// Set the layer by its one byte id, and the V7 id with it.
    fn set_layer_id(&mut self, id: u8) {
        self.patch(0, &[id]);
        if let (Some(at), Some(v7)) = (Self::V7_ID, Layer::from_id(id).v7_id()) {
            self.patch(at, &v7.to_le_bytes());
        }
    }

    /// Set the layer; returns false (and changes nothing) if this record cannot name it.
    fn set_layer(&mut self, layer: Layer) -> bool {
        if let Some(id) = layer.id() {
            self.set_layer_id(id);
            return true;
        }
        let (Some(at), Some(v7)) = (Self::V7_ID.filter(|at| at + 4 <= self.main().len()), layer.v7_id()) else { return false };
        self.patch(0, &[layer.byte()]);
        self.patch(at, &v7.to_le_bytes());
        true
    }

    fn flags(&self) -> u16 {
        rd_u16(self.main(), 1)
    }

    fn set_flags(&mut self, v: u16) {
        self.patch(1, &v.to_le_bytes());
    }

    /// A keepout on its layer, not copper: bit 9 of the flags.
    fn is_keepout(&self) -> bool {
        self.flags() & 0x200 != 0
    }

    fn set_keepout(&mut self, v: bool) {
        self.set_flags(if v { self.flags() | 0x200 } else { self.flags() & !0x200 });
    }

    /// Made by Altium's Teardrops command: bit 4 of the flags.
    fn is_teardrop(&self) -> bool {
        self.flags() & 0x10 != 0
    }

    fn set_teardrop(&mut self, v: bool) {
        self.set_flags(if v { self.flags() | 0x10 } else { self.flags() & !0x10 });
    }

    /// It cannot be moved by hand: bit 2 of the flags is off.
    fn is_locked(&self) -> bool {
        self.flags() & 0x04 == 0
    }

    fn set_locked(&mut self, v: bool) {
        self.set_flags(if v { self.flags() & !0x04 } else { self.flags() | 0x04 });
    }

    /// The number of the union a track or arc is in: the `UNIONINDEX` of its SmartUnions record.
    /// Records from old versions of Altium are too short to have one.
    fn union(&self) -> Option<u32> {
        Some(self.union_index()).filter(|&n| n != 0 && n != u32::MAX)
    }

    /// The raw number stored for the union, 0 when the record has none: `u32::MAX` where an older
    /// Altium wrote that for none.
    fn union_index(&self) -> u32 {
        Self::UNION.map_or(0, |at| rd_u32(self.main(), at))
    }

    /// False (and nothing changes) when the record cannot hold it.
    fn set_union_index(&mut self, v: u32) -> bool {
        let Some(at) = Self::UNION.filter(|at| self.main().len() >= at + 4) else { return v == 0 };
        self.patch(at, &v.to_le_bytes());
        true
    }

    /// Solder mask covers a pad or via on the board's (top, bottom): bits 5 and 6 of the flags.
    fn tented(&self) -> (bool, bool) {
        (self.flags() & 0x20 != 0, self.flags() & 0x40 != 0)
    }

    fn set_tented(&mut self, top: bool, bottom: bool) {
        self.set_flags(self.flags() & !0x60 | if top { 0x20 } else { 0 } | if bottom { 0x40 } else { 0 });
    }

    fn net(&self) -> Option<u16> {
        idx(rd_u16(self.main(), 3))
    }

    fn set_net(&mut self, v: Option<u16>) {
        self.patch(3, &unidx(v).to_le_bytes());
    }

    fn polygon(&self) -> Option<u16> {
        idx(rd_u16(self.main(), 5))
    }

    fn component(&self) -> Option<u16> {
        idx(rd_u16(self.main(), 7))
    }

    fn set_component(&mut self, v: Option<u16>) {
        self.patch(7, &unidx(v).to_le_bytes());
    }
}

/// Define a typed wrapper around [`Prim`] with `Record` and `Primitive` impls.
macro_rules! prim_type {
    ($(#[$m:meta])* $name:ident, $kind:expr, $main:expr, $v7_id:expr) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq)]
        pub struct $name(pub(crate) $crate::pcb::prim::Prim);

        impl $crate::pcb::record::Record for $name {
            fn frame(data: &[u8]) -> Option<usize> {
                if data.first() != Some(&$kind) {
                    return None;
                }
                <$crate::pcb::prim::Prim as $crate::pcb::record::Record>::frame(data)
            }
            fn from_raw(raw: Vec<u8>) -> Self {
                $name(<$crate::pcb::prim::Prim as $crate::pcb::record::Record>::from_raw(raw))
            }
            fn raw(&self) -> &[u8] {
                self.0.raw()
            }
        }

        impl $crate::pcb::prim::Primitive for $name {
            const KIND: u8 = $kind;
            const MAIN: usize = $main;
            const V7_ID: Option<usize> = $v7_id;
            fn prim(&self) -> &$crate::pcb::prim::Prim {
                &self.0
            }
            fn prim_mut(&mut self) -> &mut $crate::pcb::prim::Prim {
                &mut self.0
            }
        }
    };
}
pub(crate) use prim_type;

/// Getters and setters for an `i32` coordinate or size field at a fixed offset.
macro_rules! i32_field {
    ($get:ident, $set:ident, $off:expr) => {
        pub fn $get(&self) -> i32 {
            $crate::pcb::record::rd_i32(self.main(), $off)
        }
        pub fn $set(&mut self, v: i32) {
            self.patch($off, &v.to_le_bytes());
        }
    };
}
pub(crate) use i32_field;

macro_rules! f64_field {
    ($get:ident, $set:ident, $off:expr) => {
        pub fn $get(&self) -> f64 {
            $crate::pcb::record::rd_f64(self.main(), $off)
        }
        pub fn $set(&mut self, v: f64) {
            self.patch($off, &v.to_le_bytes());
        }
    };
}
pub(crate) use f64_field;

/// The union a track or arc belongs to (0 for none): the `UNIONINDEX` of its SmartUnions record.
/// Records from old versions of Altium are too short to have one.
macro_rules! union_field {
    () => {
        /// The raw number it stores for the union (0 for none, or `u32::MAX` where an older Altium
        /// wrote that for none).
        pub fn union_index(&self) -> u32 {
            <Self as $crate::pcb::prim::Primitive>::union_index(self)
        }
        /// False (and nothing changes) when the record cannot hold it.
        pub fn set_union_index(&mut self, v: u32) -> bool {
            <Self as $crate::pcb::prim::Primitive>::set_union_index(self, v)
        }
    };
}
pub(crate) use union_field;

#[cfg(test)]
mod tests {
    use super::Primitive;
    use crate::pcb::build;

    /// A record like `new` with `at..at + 4` of its main part changed, and its header's last four
    /// bytes, which are no union.
    fn with<T: Primitive>(mut new: T, at: usize) -> T {
        new.patch(9, &3u32.to_le_bytes());
        new.patch(at, &7u32.to_le_bytes());
        new
    }

    #[test]
    fn tracks_and_arcs_say_which_union_they_are_in() {
        assert_eq!((build::track().union(), build::arc().union()), (None, None));
        let (mut t, mut a) = (with(build::track(), 36), with(build::arc(), 48));
        assert_eq!((t.union(), a.union()), (Some(7), Some(7)));
        assert!(t.set_union_index(0) && a.set_union_index(9));
        assert_eq!((t.union(), a.union(), a.union_index()), (None, Some(9), 9));
        assert!(t.set_union_index(u32::MAX) && a.set_union_index(u32::MAX));
        assert_eq!((t.union(), a.union(), t.union_index(), a.union_index()), (None, None, u32::MAX, u32::MAX));
        // Other records have it elsewhere, if at all.
        let mut v = with(build::via(), 36);
        assert_eq!((v.union(), v.set_union_index(5), v.set_union_index(0)), (None, false, true));
        // One of an old version of Altium ends before it.
        let short = t.main()[..36].to_vec();
        t.prim_mut().replace_sub(0, &short);
        assert_eq!((t.union(), t.union_index(), t.set_union_index(5)), (None, 0, false));
    }
}
