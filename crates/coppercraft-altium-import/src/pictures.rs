//! Pictures embedded in a SchDoc: the `Storage` stream holds each image zlib-compressed under its
//! file name; image records (type 30) name the one they show.

use std::io::Cursor;

/// `(file name, raw image bytes)` for every picture in a SchDoc's `Storage` stream. One that is
/// damaged, or takes them all past [`coppercraft_altium::MAX_UNPACKED`], is left out.
pub fn storage(stream: &[u8]) -> Vec<(String, Vec<u8>)> {
    storage_within(stream, coppercraft_altium::MAX_UNPACKED)
}

fn storage_within(stream: &[u8], mut left: usize) -> Vec<(String, Vec<u8>)> {
    let le = |b: &[u8], at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    let mut out = vec![];
    // The first block is the text header (`|HEADER=Icon storage|WEIGHT=n`); the images follow.
    let mut at = 0;
    let mut first = true;
    while let Some(n) = le(stream, at) {
        let len = (n & 0x00FF_FFFF) as usize;
        let Some(block) = stream.get(at + 4..at + 4 + len) else { break };
        at += 4 + len;
        if std::mem::take(&mut first) || block.first() != Some(&0xD0) {
            continue;
        }
        let Some(&nlen) = block.get(1) else { continue };
        let nlen = nlen as usize;
        let Some(name) = block.get(2..2 + nlen) else { continue };
        let rest = &block[2 + nlen..];
        let data = rest.get(4..).unwrap_or_default();
        let name = String::from_utf8_lossy(name).into_owned();
        if let Ok(raw) = coppercraft_altium::read_unpacked(flate2::read::ZlibDecoder::new(data), &name, left)
            && !raw.is_empty()
        {
            left -= raw.len();
            out.push((name, raw));
        }
    }
    out
}

/// PNG bytes for a picture in any format the importer reads (BMP, PNG, JPEG), or `None`.
pub fn to_png(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(raw.to_vec());
    }
    let img = image::load_from_memory(raw).ok()?;
    let mut out = Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn base(name: &str) -> String {
    name.rsplit(['\\', '/']).next().unwrap_or(name).to_ascii_lowercase()
}

/// The picture an image record's `FILENAME` names (an exact match, else the same file name from
/// another folder).
pub fn find<'a>(pictures: &'a [(String, Vec<u8>)], name: &str) -> Option<&'a [u8]> {
    pictures.iter().find(|(n, _)| n == name).or_else(|| pictures.iter().find(|(n, _)| base(n) == base(name))).map(|(_, b)| b.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_that_unpack_to_too_much_are_left_out() {
        let block = |kind: &[u8]| [&(kind.len() as u32).to_le_bytes()[..], kind].concat();
        let picture = |name: &str, size: usize| {
            let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::best());
            std::io::Write::write_all(&mut z, &vec![7u8; size]).unwrap();
            let z = z.finish().unwrap();
            block(&[&[0xD0, name.len() as u8][..], name.as_bytes(), &(z.len() as u32).to_le_bytes(), &z].concat())
        };
        let stream = [block(b"|HEADER=Icon storage|WEIGHT=3\0"), picture("a", 1000), picture("bomb", 1 << 20), picture("b", 1000)].concat();
        let names = |max: usize| storage_within(&stream, max).into_iter().map(|p| p.0).collect::<Vec<_>>();
        assert_eq!(names(2 << 20), ["a", "bomb", "b"]);
        assert_eq!(names(2000), ["a", "b"]);
        assert_eq!(names(1999), ["a"], "the limit is for all of them together");
    }
}
