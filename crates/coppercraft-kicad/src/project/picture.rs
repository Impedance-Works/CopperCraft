//! Pictures on a sheet, which KiCad keeps in its file as text.

use super::board::Cx;
use super::graphic::{Frame, cell_areas};
use super::layers::names;
use super::schematic::Sx;
use crate::import::{child_text, num, p2};
use crate::sexpr::Node;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb::{Item, Kind as BoardKind, RegionKind};
use coppercraft_model::sch::{Image, Kind};
use std::io::Cursor;

/// The dots per inch of a picture that does not say.
const USUAL_PPI: f64 = 300.0;

/// The largest side and total pixels a picture may have before it is decoded.
const MAX_SIDE: u32 = 20_000;
const MAX_PIXELS: u64 = 100_000_000;

/// The bytes that `text` (base64) stands for; None when it is something else.
pub(super) fn bytes(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=' && *c != b'|') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = held << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// A whole number of dots per inch, at least one.
fn rounded_ppi(v: f64) -> f64 {
    v.round().max(1.0)
}

/// Dots per inch from pixels per metre, or the usual when there are none.
fn ppi_from_metre(v: f64) -> f64 {
    if v > 0.0 { rounded_ppi(v * 0.0254) } else { USUAL_PPI }
}

/// The width and height in millimetres: pixels over dots per inch.
fn millimetres(w: f64, h: f64, ppi: f64) -> (f64, f64) {
    (w * 25.4 / ppi, h * 25.4 / ppi)
}

/// The pixels per metre a BMP header gives.
fn bmp_ppi(raw: &[u8]) -> f64 {
    let ppm = raw.get(38..42).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
    ppi_from_metre(f64::from(ppm))
}

/// The dots per inch a JPEG's JFIF header gives.
fn jfif_ppi(raw: &[u8]) -> f64 {
    if !raw.starts_with(b"\xff\xd8\xff\xe0") || raw.get(6..11) != Some(&b"JFIF\0"[..]) {
        return USUAL_PPI;
    }
    let density = raw.get(14..16).map(|b| f64::from(u16::from_be_bytes([b[0], b[1]]))).unwrap_or(0.0);
    match (raw.get(13).copied().unwrap_or(0), density) {
        (1, d) if d > 0.0 => d,
        (2, d) if d > 0.0 => rounded_ppi(d * 2.54),
        _ => USUAL_PPI,
    }
}

/// A reader that guesses the picture's format.
fn image_reader(raw: &[u8]) -> Option<image::ImageReader<Cursor<&[u8]>>> {
    image::ImageReader::new(Cursor::new(raw)).with_guessed_format().ok()
}

/// A reader with the picture's limits set, and its width and height in pixels.
fn limited(raw: &[u8]) -> Option<(image::ImageReader<Cursor<&[u8]>>, u32, u32)> {
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(MAX_SIDE), Some(MAX_SIDE));
    let mut probe = image_reader(raw)?;
    probe.limits(limits.clone());
    let (w, h) = probe.into_dimensions().ok()?;
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    let mut reader = image_reader(raw)?;
    reader.limits(limits);
    Some((reader, w, h))
}

/// PNG bytes and the size in millimetres of a picture; JPEG and BMP are converted.
fn read(raw: &[u8]) -> Option<(Vec<u8>, (f64, f64))> {
    if raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        return size(raw).map(|s| (raw.to_vec(), s));
    }
    let ppi = if raw.starts_with(b"\xff\xd8") {
        jfif_ppi(raw)
    } else if raw.starts_with(b"BM") {
        bmp_ppi(raw)
    } else {
        return None;
    };
    let (mut reader, w, h) = limited(raw)?;
    let image = reader.decode().ok()?;
    let mut out = Cursor::new(vec![]);
    image.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some((out.into_inner(), millimetres(f64::from(w), f64::from(h), ppi)))
}

/// The pixels of a picture in any format this reads, as RGBA bytes, within the size limits.
fn pixels(raw: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let (mut reader, w, h) = limited(raw)?;
    let image = reader.decode().ok()?;
    Some((w, h, image.to_rgba8().into_raw()))
}

/// The picture bytes of an `image` node.
fn picture_bytes(n: &Node) -> Option<Vec<u8>> {
    let data: String = match n.find("data") {
        Some(Node::List(v)) => v.iter().skip(1).filter_map(Node::text).collect(),
        _ => String::new(),
    };
    bytes(&data)
}

impl Cx<'_> {
    /// A picture on the board or in a part, as the filled areas of its dark pixels on its layer.
    pub fn board_picture(&mut self, n: &Node, frame: &Frame, uuid: &str, who: &str) -> Vec<Item> {
        let Some(name) = names(n).first().map(ToString::to_string) else { return vec![] };
        let Some(layer) = self.layer(&name) else {
            self.notes.note(&format!("pictures on the KiCad layer {name}, which has no layer here, are left out"), who);
            return vec![];
        };
        let Some(raw) = picture_bytes(n) else {
            self.notes.note("a picture that cannot be read is left out", who);
            return vec![];
        };
        let Some((w, h, rgba)) = pixels(&raw) else {
            self.notes.note("a picture that cannot be read is left out", who);
            return vec![];
        };
        let scale = child_text(n, "scale").and_then(|s| s.parse::<f64>().ok()).filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
        let ppi = picture_ppi(&raw);
        let (width, height) = (mm(f64::from(w) * 25.4 / ppi * scale), mm(f64::from(h) * 25.4 / ppi * scale));
        if width <= 0 || height <= 0 {
            self.notes.note("a picture with no size is left out", who);
            return vec![];
        }
        let (mut dark, mut opaque) = (vec![], vec![]);
        for row in rgba.chunks_exact(w as usize * 4) {
            let (mut d, mut o) = (vec![false; w as usize], vec![false; w as usize]);
            for (col, cell) in row.chunks_exact(4).enumerate() {
                let on = cell[3] >= 128;
                o[col] = on;
                d[col] = on && u32::from(cell[0]) * 299 + u32::from(cell[1]) * 587 + u32::from(cell[2]) * 114 < 128_000;
            }
            dark.push(d);
            opaque.push(o);
        }
        let grid = if dark.iter().any(|row| row.iter().any(|&on| on)) { dark } else { opaque };
        let at = n.find("at");
        let point = at.map_or((0.0, 0.0), |a| (num(a, 0), num(a, 1)));
        let angle = at.map_or(0.0, |a| num(a, 2));
        let layer = frame.layer(layer);
        cell_areas(&grid, (width, height), frame.local(point), angle).into_iter().map(|polygon| {
            self.item(uuid, BoardKind::Region { layer, polygon, kind: RegionKind::Copper }, None)
        }).collect()
    }
}

/// The dots per inch a picture's header gives, or the usual when it says none.
fn picture_ppi(raw: &[u8]) -> f64 {
    if raw.starts_with(b"\xff\xd8") {
        return jfif_ppi(raw);
    }
    if raw.starts_with(b"BM") {
        return bmp_ppi(raw);
    }
    if !raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        return USUAL_PPI;
    }
    let number = |at: usize| -> Option<f64> {
        let b: [u8; 4] = raw.get(at..at + 4)?.try_into().ok()?;
        Some(f64::from(u32::from_be_bytes(b)))
    };
    let mut at = 8;
    while let Some(len) = number(at) {
        let Some(kind) = raw.get(at + 4..at + 8) else { break };
        if kind == b"pHYs" && raw.get(at + 16) == Some(&1) && let Some(per_metre) = number(at + 8).filter(|v| *v > 0.0) {
            return ppi_from_metre(per_metre);
        }
        if kind == b"IDAT" {
            break;
        }
        at += len as usize + 12;
    }
    USUAL_PPI
}

/// The width and height of a PNG in millimetres.
fn size(png: &[u8]) -> Option<(f64, f64)> {
    let number = |at: usize| Some(f64::from(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?)));
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let (w, h) = (number(16)?, number(20)?);
    if w <= 0.0 || h <= 0.0 || w > f64::from(MAX_SIDE) || h > f64::from(MAX_SIDE) || w * h > MAX_PIXELS as f64 {
        return None;
    }
    Some(millimetres(w, h, picture_ppi(png)))
}

impl Sx<'_> {
    pub fn picture(&mut self, n: &Node) {
        let Some((png, (w, h))) = picture_bytes(n).and_then(|b| read(&b)) else {
            return self.notes.note("a picture that cannot be read is left out", "");
        };
        let scale = child_text(n, "scale").and_then(|s| s.parse::<f64>().ok()).unwrap_or(1.0);
        let (at, half) = (self.point(p2(n, "at")), pt(mm(w * scale / 2.0), mm(h * scale / 2.0)));
        let (a, b) = (pt(at.x.saturating_sub(half.x), at.y.saturating_sub(half.y)), pt(at.x.saturating_add(half.x), at.y.saturating_add(half.y)));
        let hash = self.project.add_image(png);
        self.push(n, Kind::Image(Image { a, b, hash, keep_aspect: false, border: false }), Default::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bmp(width: i32, height: i32, per_metre: i32) -> Vec<u8> {
        let mut b = vec![0u8; 54];
        b[..2].copy_from_slice(b"BM");
        b[10..14].copy_from_slice(&54u32.to_le_bytes());
        b[14..18].copy_from_slice(&40u32.to_le_bytes());
        b[18..22].copy_from_slice(&width.to_le_bytes());
        b[22..26].copy_from_slice(&height.to_le_bytes());
        b[26..28].copy_from_slice(&1u16.to_le_bytes());
        b[28..30].copy_from_slice(&24u16.to_le_bytes());
        b[38..42].copy_from_slice(&per_metre.to_le_bytes());
        b
    }

    #[test]
    fn text_becomes_the_bytes_of_a_picture() {
        assert_eq!(bytes("TWFu\nTWE=").unwrap(), b"ManMa");
        assert!(bytes("not base64!").is_none());
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\x01\x2c\0\0\x02\x58\x08\x02\0\0\0crc!".to_vec();
        assert_eq!(size(&png), Some((25.4, 50.8)));
        png.extend(b"\0\0\0\x09pHYs\0\0\x17\x12\0\0\x17\x12\x01crc!");
        assert_eq!(size(&png).map(|s| s.0.round()), Some(51.0), "150 dots per inch");
        assert!(size(b"\xff\xd8\xff").is_none());
    }

    #[test]
    fn a_bmp_becomes_a_png_of_its_size() {
        let mut raw = bmp(2, 1, 10_000);
        raw.extend([0x00, 0x00, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00]);
        let (png, (w, h)) = read(&raw).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!((w - 0.2).abs() < 1e-9 && (h - 0.1).abs() < 1e-9, "{w} x {h} mm");
    }

    #[test]
    fn a_jfif_header_says_its_dots_per_inch() {
        let jfif = |units: u8, density: u16| {
            let mut raw = b"\xff\xd8\xff\xe0\0\x10JFIF\0\x01\x01".to_vec();
            raw.push(units);
            raw.extend(density.to_be_bytes());
            raw.extend(density.to_be_bytes());
            raw
        };
        assert_eq!(jfif_ppi(&jfif(1, 150)), 150.0);
        assert_eq!(jfif_ppi(&jfif(2, 59)), 150.0);
        assert_eq!(jfif_ppi(&jfif(0, 1)), USUAL_PPI);
        assert_eq!(jfif_ppi(&jfif(1, 0)), USUAL_PPI);
        assert_eq!(jfif_ppi(b"\xff\xd8\xff"), USUAL_PPI);
    }

    #[test]
    fn damaged_pictures_are_left_out() {
        assert!(read(b"\xff\xd8\xff\xe0").is_none());
        assert!(read(b"BM\0").is_none());
        assert!(read(b"not a picture").is_none());
        assert!(read(&bmp(2, 1, 0)).is_none());
    }

    #[test]
    fn a_bmp_that_is_too_large_is_refused() {
        assert!(read(&bmp(60_000, 60_000, 0)).is_none());
        assert!(read(&bmp(11_000, 11_000, 0)).is_none());
    }
}
