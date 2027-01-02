//! Where the known fields of a binary board primitive are. Checked against the values the free
//! altium_monkey reader shows for the same records; what is not listed is compared as bytes.

use super::record::{Rec, Value};
use crate::pcb::record::{idx, rd_f64, rd_i32, rd_u16, rd_u32};

#[derive(Clone, Copy)]
pub(super) enum Kind {
    /// A code or flag in one byte.
    Byte,
    Word,
    /// A number that is not a length.
    Long,
    /// A length in ten thousandths of a mil.
    Length,
    Real,
    /// The flag bits of the common header.
    Flags,
    /// A number of a record in this table, `0xFFFF` for none.
    Index(&'static str),
    /// One code or flag each.
    Bytes(usize),
    /// One length per layer.
    Lengths(usize),
    /// UTF-16 text up to a zero, with old memory after it.
    Wide(usize),
}
use Kind::*;

impl Kind {
    fn size(self) -> usize {
        match self {
            Byte => 1,
            Word | Flags | Index(_) => 2,
            Long | Length => 4,
            Real => 8,
            Bytes(n) | Wide(n) => n,
            Lengths(n) => 4 * n,
        }
    }
}

pub(super) type Field = (usize, Kind, &'static str);

pub(super) const HEADER: &[Field] = &[
    (0, Byte, "layer"),
    (1, Flags, "flags"),
    (3, Index("Nets6"), "net"),
    (5, Index("Polygons6"), "polygon"),
    (7, Index("Components6"), "component"),
    (9, Long, "union"),
];

pub(super) const TRACK: &[Field] = &[
    (13, Length, "x1"),
    (17, Length, "y1"),
    (21, Length, "x2"),
    (25, Length, "y2"),
    (29, Length, "width"),
    (33, Word, "piece of the pour"),
    (35, Length, "solder mask expansion"),
    (41, Long, "full layer number"),
    (45, Byte, "keepout restrictions"),
];

pub(super) const ARC: &[Field] = &[
    (13, Length, "centre x"),
    (17, Length, "centre y"),
    (21, Length, "radius"),
    (25, Real, "start angle"),
    (33, Real, "end angle"),
    (41, Length, "width"),
    (45, Word, "piece of the pour"),
    (47, Length, "solder mask expansion"),
    (52, Long, "full layer number"),
    (56, Byte, "keepout restrictions"),
];

pub(super) const FILL: &[Field] = &[
    (13, Length, "x1"),
    (17, Length, "y1"),
    (21, Length, "x2"),
    (25, Length, "y2"),
    (29, Real, "rotation"),
    (42, Long, "full layer number"),
    (46, Byte, "keepout restrictions"),
];

pub(super) const VIA: &[Field] = &[
    (13, Length, "x"),
    (17, Length, "y"),
    (21, Length, "diameter"),
    (25, Length, "hole size"),
    (29, Byte, "from layer"),
    (30, Byte, "to layer"),
    (31, Byte, "plane connect style"),
    (32, Length, "relief conductor width"),
    (36, Word, "relief conductors"),
    (38, Length, "relief gap"),
    (42, Length, "plane relief expansion"),
    (46, Length, "plane clearance"),
    (50, Length, "paste mask expansion"),
    (54, Length, "solder mask expansion"),
    (58, Bytes(8), "rule or manual settings"),
    (66, Byte, "solder mask expansion mode"),
    (70, Long, "user union"),
    (74, Byte, "diameter mode"),
    (75, Lengths(32), "diameters by layer"),
    (242, Length, "bottom solder mask expansion"),
];

pub(super) const PAD: &[Field] = &[
    (13, Length, "x"),
    (17, Length, "y"),
    (21, Length, "top size x"),
    (25, Length, "top size y"),
    (29, Length, "middle size x"),
    (33, Length, "middle size y"),
    (37, Length, "bottom size x"),
    (41, Length, "bottom size y"),
    (45, Length, "hole size"),
    (49, Byte, "top shape"),
    (50, Byte, "middle shape"),
    (51, Byte, "bottom shape"),
    (52, Real, "rotation"),
    (60, Byte, "plated"),
    (62, Byte, "size mode"),
    (67, Byte, "plane connect style"),
    (68, Length, "relief conductor width"),
    (72, Word, "relief conductors"),
    (74, Length, "relief gap"),
    (78, Length, "plane relief expansion"),
    (82, Length, "plane clearance"),
    (86, Length, "paste mask expansion"),
    (90, Length, "solder mask expansion"),
    (95, Bytes(6), "rule or manual settings"),
    (101, Byte, "paste mask expansion mode"),
    (102, Byte, "solder mask expansion mode"),
    (106, Long, "user union"),
    (114, Long, "full layer number"),
    (120, Byte, "separate bottom solder mask"),
    (121, Length, "bottom solder mask expansion"),
];

/// The pad's part 5: sizes, shapes and removed pad flags by layer, and the slot.
pub(super) const PAD_LAYERS: &[Field] = &[
    (0, Lengths(29), "inner sizes x"),
    (116, Lengths(29), "inner sizes y"),
    (232, Bytes(29), "inner shapes"),
    (262, Byte, "hole shape"),
    (263, Length, "slot length"),
    (267, Real, "slot rotation"),
    (532, Bytes(32), "shapes by layer"),
    (564, Bytes(32), "corner radii by layer"),
    (596, Bytes(32), "removed pad flags by layer"),
];

pub(super) const TEXT: &[Field] = &[
    (13, Length, "x"),
    (17, Length, "y"),
    (21, Length, "height"),
    (25, Word, "stroke font"),
    (27, Real, "rotation"),
    (35, Byte, "mirrored"),
    (36, Length, "stroke width"),
    (40, Byte, "is the comment"),
    (41, Byte, "is the designator"),
    (43, Byte, "font type"),
    (44, Byte, "bold"),
    (45, Byte, "italic"),
    (46, Wide(64), "font name"),
    (110, Byte, "inverted"),
    (111, Length, "inverted margin"),
    (119, Long, "user union"),
    (124, Length, "box width"),
    (128, Length, "box height"),
    (132, Byte, "justification"),
    (133, Length, "inverted text offset"),
    (137, Length, "barcode width"),
    (141, Length, "barcode height"),
    (145, Length, "barcode margin x"),
    (149, Length, "barcode margin y"),
    (153, Length, "barcode bar width"),
    (226, Long, "full layer number"),
    (230, Byte, "is a frame"),
];

/// Read `fields` of `b` into `rec`. The bytes between them become attributes of `part`; with a
/// `part` name their offsets count within it. A field past the end is left out.
pub(super) fn read(rec: &mut Rec, part: &str, b: &[u8], tables: &[&[Field]]) {
    let mut done = 0;
    for &(at, kind, name) in tables.iter().copied().flatten() {
        if at + kind.size() > b.len() {
            break;
        }
        gap(rec, part, b, done, at);
        done = at + kind.size();
        let v = match kind {
            Byte => Value::Int(b[at].into()),
            Word => Value::Int(rd_u16(b, at).into()),
            Long => Value::Int(rd_u32(b, at).into()),
            Length => Value::Length(rd_i32(b, at).into()),
            Real => Value::Real(rd_f64(b, at)),
            Flags => Value::Bits(rd_u16(b, at)),
            Index(t) => Value::Ref(t, idx(rd_u16(b, at)).map(usize::from)),
            Bytes(n) => Value::Text(format!("{:?}", &b[at..at + n])),
            Lengths(n) => Value::List((0..n).map(|i| rd_i32(b, at + 4 * i).into()).collect()),
            Wide(n) => {
                let units: Vec<u16> = (0..n / 2).map(|i| rd_u16(b, at + 2 * i)).collect();
                let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
                rec.put(format!("{name}{}", super::record::STALE), Value::Text(format!("{:x?}", &units[end..])));
                Value::Text(String::from_utf16_lossy(&units[..end]))
            }
        };
        rec.put(name, v);
    }
    gap(rec, part, b, done, b.len());
}

/// The bytes from `from` to `to`, which have no field.
fn gap(rec: &mut Rec, part: &str, b: &[u8], from: usize, to: usize) {
    if from < to {
        rec.put(format!("{part}@{from}"), Value::Bytes(from, b[from..to].to_vec()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pad_size_and_shape_block_is_read_at_its_own_offsets() {
        let mut b = vec![0u8; 651];
        b[532] = 9;
        b[564] = 25;
        b[596] = 1;
        let mut rec = Rec::default();
        read(&mut rec, "part 5", &b, &[PAD_LAYERS]);
        let field = |name: &str| rec.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        assert_eq!(field("shapes by layer"), Some(Value::Text(format!("{:?}", &b[532..564]))));
        assert_eq!(field("corner radii by layer"), Some(Value::Text(format!("{:?}", &b[564..596]))));
        assert_eq!(field("removed pad flags by layer"), Some(Value::Text(format!("{:?}", &b[596..628]))));
    }
}
