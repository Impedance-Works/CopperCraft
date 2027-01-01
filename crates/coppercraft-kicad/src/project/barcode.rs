//! Linear barcodes on a KiCad board: their bars as filled areas on the layer they are on, and their text.

use super::board::Cx;
use super::graphic::{Frame, cell_areas};
use super::layers::names;
use super::text::{Style, yes};
use crate::import::{child_text, num};
use crate::sexpr::Node;
use coppercraft_model::geom::{Point, mm, pt};
use coppercraft_model::pcb::{Item, Kind, RegionKind, TextFont};

const CODE128: [&str; 103] = [
    "11011001100",
    "11001101100",
    "11001100110",
    "10010011000",
    "10010001100",
    "10001001100",
    "10011001000",
    "10011000100",
    "10001100100",
    "11001001000",
    "11001000100",
    "11000100100",
    "10110011100",
    "10011011100",
    "10011001110",
    "10111001100",
    "10011101100",
    "10011100110",
    "11001110010",
    "11001011100",
    "11001001110",
    "11011100100",
    "11001110100",
    "11101101110",
    "11101001100",
    "11100101100",
    "11100100110",
    "11101100100",
    "11100110100",
    "11100110010",
    "11011011000",
    "11011000110",
    "11000110110",
    "10100011000",
    "10001011000",
    "10001000110",
    "10110001000",
    "10001101000",
    "10001100010",
    "11010001000",
    "11000101000",
    "11000100010",
    "10110111000",
    "10110001110",
    "10001101110",
    "10111011000",
    "10111000110",
    "10001110110",
    "11101110110",
    "11010001110",
    "11000101110",
    "11011101000",
    "11011100010",
    "11011101110",
    "11101011000",
    "11101000110",
    "11100010110",
    "11101101000",
    "11101100010",
    "11100011010",
    "11101111010",
    "11001000010",
    "11110001010",
    "10100110000",
    "10100001100",
    "10010110000",
    "10010000110",
    "10000101100",
    "10000100110",
    "10110010000",
    "10110000100",
    "10011010000",
    "10011000010",
    "10000110100",
    "10000110010",
    "11000010010",
    "11001010000",
    "11110111010",
    "11000010100",
    "10001111010",
    "10100111100",
    "10010111100",
    "10010011110",
    "10111100100",
    "10011110100",
    "10011110010",
    "11110100100",
    "11110010100",
    "11110010010",
    "11011011110",
    "11011110110",
    "11110110110",
    "10101111000",
    "10100011110",
    "10001011110",
    "10111101000",
    "10111100010",
    "11110101000",
    "11110100010",
    "10111011110",
    "10111101110",
    "11101011110",
    "11110101110",
];

const CODE39_CHARS: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%*";
const CODE39: [&str; 44] = [
    "000110100",
    "100100001",
    "001100001",
    "101100000",
    "000110001",
    "100110000",
    "001110000",
    "000100101",
    "100100100",
    "001100100",
    "100001001",
    "001001001",
    "101001000",
    "000011001",
    "100011000",
    "001011000",
    "000001101",
    "100001100",
    "001001100",
    "000011100",
    "100000011",
    "001000011",
    "101000010",
    "000010011",
    "100010010",
    "001010010",
    "000000111",
    "100000110",
    "001000110",
    "000010110",
    "110000001",
    "011000001",
    "111000000",
    "010010001",
    "110010000",
    "011010000",
    "010000101",
    "110000100",
    "011000100",
    "010101000",
    "010100010",
    "010001010",
    "000101010",
    "010010100",
];

impl Cx<'_> {
    /// A barcode on the board or in a part, as its filled bars and its text.
    pub fn barcode(&mut self, n: &Node, frame: &Frame, uuid: &str, who: &str) -> Vec<Item> {
        let Some(name) = names(n).first().map(ToString::to_string) else { return vec![] };
        let Some(layer) = self.layer(&name) else {
            self.notes.note(&format!("barcodes on the KiCad layer {name}, which has no layer here, are left out"), who);
            return vec![];
        };
        let at = n.find("at");
        let point = at.map_or((0.0, 0.0), |a| (num(a, 0), num(a, 1)));
        let angle = at.map_or(0.0, |a| num(a, 2)).rem_euclid(360.0);
        let size = n.find("size");
        let (width, height) = size.map_or((0, 0), |s| (mm(num(s, 0)), mm(num(s, 1))));
        if width <= 0 || height <= 0 {
            self.notes.note("a barcode with no size is left out", who);
            return vec![];
        }
        let text = self.resolve(child_text(n, "text").unwrap_or(""), who);
        let kind = child_text(n, "type").unwrap_or("qr");
        // KiCad keeps a barcode where it is on the board, also in a part: the part's place, turn and
        // side say nothing of it. One on a back layer is seen from the back, all of it.
        let centre = pt(mm(point.0), mm(-point.1));
        let back = name.starts_with("B.");
        let from_middle = |p: Point| centre + pt(if back { -p.x } else { p.x }, p.y).rotated(angle);
        let on_board = |p: Point| frame.place.unapply(from_middle(p));
        let grid = if yes(n, "knockout") { Err("CopperCraft cannot yet draw a knockout barcode") } else { modules(kind, &text) };
        let grid = match grid {
            Ok(bars) => vec![bars],
            Err(why) => {
                // Each is named with where it is in KiCad, whose Y is down the page.
                let part = if who.is_empty() { String::new() } else { format!(" of {who}") };
                let at = format!("{kind} barcode{part} at {}, {} mm", centre.x as f64 / 1e6, -centre.y as f64 / 1e6);
                self.notes.fab(&format!("the {at} is left out: {why}"), who);
                return vec![];
            }
        };
        let placed = frame.layer(layer);
        let mut out: Vec<Item> = cell_areas(&grid, (width, height), Point::ZERO, 0.0).into_iter().map(|mut polygon| {
            polygon.outline.iter_mut().for_each(|p| *p = on_board(*p));
            self.item(uuid, Kind::Region { layer: placed, polygon, kind: RegionKind::Copper }, None)
        }).collect();
        let height_of_text = mm(child_text(n, "text_height").and_then(|t| t.parse().ok()).unwrap_or(1.27));
        if !yes(n, "hide") && !text.trim().is_empty() && height_of_text > 0 {
            // KiCad's letters are an eighth of their height wide, centred with their top 1 mm under the bars.
            let s = Style { height: height_of_text, width: height_of_text, stroke: height_of_text / 8, font: TextFont::Stroke, across: 0, up: -1, mirror: back, keep: None };
            let top = from_middle(pt(0, -(height / 2 + mm(1.0))));
            out.extend(self.lines(&[&text], &s, (top, angle), None, (frame, layer), uuid));
        }
        out
    }
}

/// A barcode's modules from left to right, or why it cannot be drawn as one that scans.
fn modules(kind: &str, text: &str) -> Result<Vec<bool>, &'static str> {
    match kind {
        "code39" if !text.is_empty() && text.chars().all(|c| c != '*' && CODE39_CHARS.contains(c.to_ascii_uppercase())) => Ok(code39(text)),
        "code128" if !text.is_empty() && text.bytes().all(|b| (32..=126).contains(&b)) => Ok(code128(text)),
        "code39" | "code128" => Err("it has no text, or characters its type cannot hold"),
        _ => Err("CopperCraft cannot yet draw a QR, Micro QR or Data Matrix code that scans"),
    }
}

/// A linear barcode's modules.
fn code39(text: &str) -> Vec<bool> {
    let mut chars: Vec<char> = text.chars().map(|c| c.to_ascii_uppercase()).collect();
    chars.insert(0, '*');
    chars.push('*');
    let mut bits = vec![];
    for (i, ch) in chars.iter().enumerate() {
        let pattern = CODE39[CODE39_CHARS.find(*ch).unwrap_or(43)];
        for (j, b) in pattern.chars().enumerate() {
            let dark = j.is_multiple_of(2);
            for _ in 0..if b == '1' { 2 } else { 1 } {
                bits.push(dark);
            }
        }
        if i + 1 < chars.len() {
            bits.push(false);
        }
    }
    bits
}

/// The symbols of a Code 128 barcode for printable ASCII: letters in set B, and runs of digits two
/// to a symbol in set C where that is shorter, as KiCad chooses them.
fn code128_symbols(text: &[u8]) -> Vec<usize> {
    let digits = |from: usize| text[from..].iter().take_while(|b| b.is_ascii_digit()).count();
    let mut pairs = digits(0) >= 2;
    let mut codes = vec![if pairs { 105 } else { 104 }];
    let mut i = 0;
    while i < text.len() {
        let run = digits(i);
        if pairs && run >= 2 {
            codes.push(usize::from((text[i] - b'0') * 10 + (text[i + 1] - b'0')));
            i += 2;
        } else if pairs {
            codes.push(100);
            pairs = false;
        } else if (i + run == text.len() && run >= 2 && run.is_multiple_of(2)) || (i + run < text.len() && run >= 4) {
            codes.push(99);
            pairs = true;
        } else {
            codes.push(usize::from(text[i] - b' '));
            i += 1;
        }
    }
    codes
}

/// A Code 128 barcode's modules, with its start, check symbol and stop.
fn code128(text: &str) -> Vec<bool> {
    let codes = code128_symbols(text.as_bytes());
    let sum: usize = codes.iter().enumerate().map(|(i, c)| i.max(1) * c).sum();
    let start = if codes[0] == 105 { "11010011100" } else { "11010010000" };
    let rest = codes.iter().copied().skip(1).chain([sum % 103]).map(|c| CODE128[c]);
    [start].into_iter().chain(rest).chain(["1100011101011"]).flat_map(|p| p.chars().map(|b| b == '1')).collect()
}
