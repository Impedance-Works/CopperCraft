//! Files embedded in a KiCad board: the STEP models are kept for the parts that name them.

use crate::sexpr::Node;
use std::collections::BTreeMap;
use std::io::{Cursor, Read};

/// The most bytes a decompressed file may take, as KiCad allows.
const MAX_BYTES: u64 = 1 << 30;

/// The bytes of a zstd-compressed file, or None when they cannot be read.
fn unpack(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut d = ruzstd::decoding::StreamingDecoder::new(Cursor::new(data)).ok()?;
    d.take(MAX_BYTES + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= MAX_BYTES).then_some(out)
}

/// The embedded model files of a board, by name, and how many embedded files are of other kinds.
pub(super) fn models(root: &Node) -> (BTreeMap<String, Vec<u8>>, usize) {
    let (mut out, mut other) = (BTreeMap::new(), 0);
    for group in root.find_all("embedded_files") {
        for f in group.find_all("file") {
            let name = f.find("name").and_then(|n| n.arg(0)).unwrap_or("");
            if f.find("type").and_then(|n| n.arg(0)) != Some("model") {
                other += 1;
                continue;
            }
            let data: String = match f.find("data") {
                Some(Node::List(v)) => v.iter().skip(1).filter_map(Node::text).collect(),
                _ => String::new(),
            };
            if let Some(bytes) = super::picture::bytes(&data).and_then(|z| unpack(&z)) && !name.is_empty() {
                out.insert(name.to_string(), bytes);
            }
        }
    }
    (out, other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sexpr::parse;

    #[test]
    fn an_embedded_step_model_is_unpacked() {
        let root = parse("(kicad_pcb (embedded_files (file (name \"part.step\") (type model) (data |KLUv/QRghQEAZAJJU08tMTAzMDMtMjE7CkhFQURFUjsKRU5EU0VDOwpEQVRBRU5ELQIAU0migOcTvJ1J5A==|)) (file (name \"notes.txt\") (type other) (data |eA==|))))").unwrap();
        let (models, other) = models(&root);
        assert_eq!(other, 1);
        assert_eq!(models.get("part.step").map(Vec::as_slice), Some(&b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n"[..]));
    }
}
