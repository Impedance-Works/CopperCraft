//! Models/Data and Models/N: embedded 3D models. `Models/Data` is a list of property records
//! (`ID`, `NAME`, `ROTX/Y/Z`, `DZ`, `CHECKSUM`, `EMBED`), and the Nth record's STEP file is the
//! zlib compressed stream `Models/N`.

use super::props::PropRecord;
use super::record::Record;
use crate::MAX_UNPACKED;

/// One `Models/Data` entry.
#[derive(Debug, Clone, PartialEq)]
pub struct Model(pub PropRecord);

impl Record for Model {
    fn frame(data: &[u8]) -> Option<usize> {
        PropRecord::frame(data)
    }

    fn from_raw(raw: Vec<u8>) -> Self {
        Model(PropRecord::from_raw(raw))
    }

    fn raw(&self) -> &[u8] {
        self.0.raw()
    }
}

impl Model {
    pub fn id(&self) -> Option<String> {
        self.0.get("ID")
    }

    pub fn name(&self) -> Option<String> {
        self.0.get("NAME")
    }

    pub fn embedded(&self) -> bool {
        self.0.get_bool("EMBED").unwrap_or(false)
    }
}

/// Decompress a zlib stream (RFC 1950 wrapper around RFC 1951 deflate). `None` on corrupt data,
/// and on more than [`MAX_UNPACKED`].
pub fn zlib_decompress(data: &[u8]) -> Option<Vec<u8>> {
    zlib_decompress_within(data, MAX_UNPACKED)
}

/// [`zlib_decompress`], `None` when it comes to more than `max` bytes.
pub fn zlib_decompress_within(data: &[u8], max: usize) -> Option<Vec<u8>> {
    if data.len() < 6 || data[0] & 0x0F != 8 || (u16::from(data[0]) << 8 | u16::from(data[1])) % 31 != 0 {
        return None;
    }
    inflate(&data[2..], max)
}

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    bit: u32,
    nbits: u32,
}

impl Bits<'_> {
    fn need(&mut self, n: u32) -> Option<()> {
        while self.nbits < n {
            self.bit |= u32::from(*self.d.get(self.pos)?) << self.nbits;
            self.pos += 1;
            self.nbits += 8;
        }
        Some(())
    }

    fn get(&mut self, n: u32) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        self.need(n)?;
        let v = self.bit & ((1u32 << n) - 1);
        self.bit >>= n;
        self.nbits -= n;
        Some(v)
    }
}

struct Huff {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huff {
    fn new(lengths: &[u8]) -> Huff {
        let mut counts = [0u16; 16];
        for &l in lengths {
            counts[l as usize] += 1;
        }
        counts[0] = 0;
        let mut offs = [0u16; 16];
        for i in 1..16 {
            offs[i] = offs[i - 1] + counts[i - 1];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (s, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[offs[l as usize] as usize] = s as u16;
                offs[l as usize] += 1;
            }
        }
        Huff { counts, symbols }
    }

    fn decode(&self, b: &mut Bits) -> Option<u16> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= b.get(1)? as i32;
            let count = i32::from(self.counts[len]);
            if code - count < first {
                return self.symbols.get((index + (code - first)) as usize).copied();
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        None
    }
}

const LEN_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

fn inflate(data: &[u8], max: usize) -> Option<Vec<u8>> {
    let mut b = Bits { d: data, pos: 0, bit: 0, nbits: 0 };
    let mut out: Vec<u8> = Vec::with_capacity(data.len() * 4);
    loop {
        let last = b.get(1)?;
        match b.get(2)? {
            0 => {
                b.bit = 0;
                b.nbits = 0;
                let len = u16::from_le_bytes([*b.d.get(b.pos)?, *b.d.get(b.pos + 1)?]) as usize;
                b.pos += 4;
                out.extend_from_slice(b.d.get(b.pos..b.pos + len)?);
                b.pos += len;
            }
            t @ (1 | 2) => {
                let (lit, dist) = if t == 1 {
                    let mut l = [8u8; 288];
                    l[144..256].fill(9);
                    l[256..280].fill(7);
                    (Huff::new(&l), Huff::new(&[5u8; 30]))
                } else {
                    let nlen = b.get(5)? as usize + 257;
                    let ndist = b.get(5)? as usize + 1;
                    let ncode = b.get(4)? as usize + 4;
                    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                    let mut cl = [0u8; 19];
                    for &o in ORDER.iter().take(ncode) {
                        cl[o] = b.get(3)? as u8;
                    }
                    let ch = Huff::new(&cl);
                    let mut lengths = vec![0u8; nlen + ndist];
                    let mut i = 0;
                    while i < nlen + ndist {
                        let sym = ch.decode(&mut b)?;
                        if sym < 16 {
                            lengths[i] = sym as u8;
                            i += 1;
                        } else {
                            let (val, rep) = match sym {
                                16 => (*lengths.get(i.checked_sub(1)?)?, 3 + b.get(2)? as usize),
                                17 => (0, 3 + b.get(3)? as usize),
                                _ => (0, 11 + b.get(7)? as usize),
                            };
                            if i + rep > nlen + ndist {
                                return None;
                            }
                            lengths[i..i + rep].fill(val);
                            i += rep;
                        }
                    }
                    (Huff::new(&lengths[..nlen]), Huff::new(&lengths[nlen..]))
                };
                loop {
                    if out.len() > max {
                        return None;
                    }
                    let sym = lit.decode(&mut b)? as usize;
                    match sym {
                        0..=255 => out.push(sym as u8),
                        256 => break,
                        _ => {
                            let s = sym - 257;
                            let len = usize::from(*LEN_BASE.get(s)?) + b.get(u32::from(LEN_EXTRA[s]))? as usize;
                            let ds = dist.decode(&mut b)? as usize;
                            let d = usize::from(*DIST_BASE.get(ds)?) + b.get(u32::from(DIST_EXTRA[ds]))? as usize;
                            if d > out.len() {
                                return None;
                            }
                            for _ in 0..len {
                                out.push(out[out.len() - d]);
                            }
                        }
                    }
                }
            }
            _ => return None,
        }
        if out.len() > max {
            return None;
        }
        if last == 1 {
            return Some(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_and_fixed_blocks() {
        // zlib stored block: "abc"
        let stored = [0x78, 0x01, 0x01, 0x03, 0x00, 0xFC, 0xFF, b'a', b'b', b'c', 0, 0, 0, 0];
        assert_eq!(zlib_decompress(&stored).unwrap(), b"abc");
        // zlib fixed huffman block for "hello hello hello" produced by zlib level 6
        let fixed = [0x78, 0x9c, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0x40, 0x90, 0x00, 0x3a, 0x2e, 0x06, 0x7d];
        assert_eq!(zlib_decompress(&fixed).unwrap(), b"hello hello hello");
        assert!(zlib_decompress(b"nope!!").is_none());
        // No more than asked for, packed or stored.
        for (z, n) in [(&fixed[..], 17), (&stored[..], 3)] {
            assert!(zlib_decompress_within(z, n).is_some() && zlib_decompress_within(z, n - 1).is_none());
        }
    }

    #[test]
    fn model_fields() {
        let m = Model(PropRecord::from_pairs(&[("ID", "{X}"), ("NAME", "a.step"), ("EMBED", "TRUE"), ("ROTX", "90.000")]));
        assert_eq!(m.id().as_deref(), Some("{X}"));
        assert!(m.embedded());
    }
}
