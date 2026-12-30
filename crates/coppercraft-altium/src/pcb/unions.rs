//! UnionNames: the names of the board's unions, by union index. The unions' own records are in
//! SmartUnions (text properties), and a track or arc says which one it is in.

use super::record::rd_u32;

/// The `UnionNames` stream: a count, then for each name its union index, its length in bytes and
/// the text as UTF-16 with a closing NUL.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UnionNames(pub Vec<(u32, String)>);

impl UnionNames {
    /// None when the bytes are anything else, so they are then kept as they are.
    pub fn decode(bytes: &[u8]) -> Option<UnionNames> {
        let mut at = 4;
        let mut out = UnionNames::default();
        for _ in 0..rd_u32(bytes.get(..4)?, 0) {
            let head = bytes.get(at..at + 8)?;
            let (index, n) = (rd_u32(head, 0), rd_u32(head, 4) as usize);
            let text = bytes.get(at + 8..(at + 8).checked_add(n)?)?;
            let wide: Vec<u16> = text.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            out.0.push((index, String::from_utf16(wide.strip_suffix(&[0])?).ok()?));
            at += 8 + n;
        }
        (out.encode() == bytes).then_some(out)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = (self.0.len() as u32).to_le_bytes().to_vec();
        for (index, name) in &self.0 {
            let text: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            out.extend(index.to_le_bytes());
            out.extend((text.len() as u32).to_le_bytes());
            out.extend(text);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_survive_a_round_trip_and_other_bytes_are_refused() {
        let n = UnionNames(vec![(7, "Interactive Length Tunings 1".into()), (12, "Ω".into())]);
        let bytes = n.encode();
        assert_eq!(UnionNames::decode(&bytes), Some(n));
        assert_eq!(UnionNames::decode(&bytes[..bytes.len() - 1]), None);
        assert_eq!(UnionNames::decode(&[]), None);
    }
}
