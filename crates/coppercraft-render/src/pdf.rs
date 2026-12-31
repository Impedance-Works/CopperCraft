//! A small vector PDF writer: pages of stroked and filled paths, circles, text in the bundled
//! faces (`coppercraft_shapes::ttf::face` picks the face for a font name; subsets are embedded so
//! every reader shows the same glyphs and the text copies and searches) and PNG pictures. Coordinates are points
//! (1/72 inch), Y up from the bottom left of the page.

use std::collections::{BTreeMap, BTreeSet};
use coppercraft_shapes::ttf::Face;
use std::fmt::Write;

/// Points per millimetre.
pub const PT_PER_MM: f32 = 72.0 / 25.4;
/// A4 landscape and portrait, in points.
pub const A4_LANDSCAPE: (f32, f32) = (841.89, 595.28);
pub const A4_PORTRAIT: (f32, f32) = (595.28, 841.89);
/// A3 landscape.
pub const A3_LANDSCAPE: (f32, f32) = (1190.55, 841.89);

pub type Xy = (f32, f32);

#[derive(Debug, Clone, Default)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    content: String,
    /// The layer (optional content group) being written, and every layer used.
    layer: Option<&'static str>,
    layers: BTreeSet<&'static str>,
    /// Opacities used, each a graphics state in the page's resources.
    alphas: BTreeSet<u8>,
    /// Pictures, each an image XObject `/Im<n>` with its opacity as a soft mask.
    images: Vec<Image>,
    /// Clickable areas.
    links: Vec<Link>,
    /// Notes readers show on hover (what Altium's Smart PDF embeds as component and net information).
    notes: Vec<Note>,
    /// The faces the page's text uses, with the characters set in each (by PostScript name).
    fonts: BTreeMap<&'static str, (Face, BTreeSet<char>)>,
}

// Use stable character IDs across pages, even when multiple characters share a font glyph.
type FontCids = BTreeMap<char, (u16, u16)>;

thread_local! {
    static FONT_CIDS: std::cell::RefCell<BTreeMap<&'static str, FontCids>> = Default::default();
}

fn font_cids<T>(font: &Face, read: impl FnOnce(&FontCids) -> T) -> T {
    FONT_CIDS.with(|cache| {
        let mut cache = cache.borrow_mut();
        let mapping = cache.entry(font.ps_name).or_insert_with(|| {
            let parsed = ttf_parser::Face::parse(font.data, 0).expect("bundled font parses");
            let mut chars = BTreeSet::new();
            if let Some(cmap) = parsed.tables().cmap {
                for table in cmap.subtables.into_iter().filter(|table| table.is_unicode()) {
                    table.codepoints(|code| chars.extend(char::from_u32(code)));
                }
            }
            chars.into_iter()
                .filter_map(|character| parsed.glyph_index(character).map(|glyph| (character, glyph.0)))
                .zip(1..=u16::MAX)
                .map(|((character, glyph), cid)| (character, (cid, glyph)))
                .collect()
        });
        read(mapping)
    })
}

/// A font as a sheet records it: a name (Times New Roman, Arial, ...), bold and italic. The face
/// it draws in comes from `coppercraft_shapes::ttf::face`, the one mapping the canvas uses too.
#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
}

impl Style {
    pub fn new(family: &str, bold: bool, italic: bool) -> Style {
        Style { family: family.into(), bold, italic }
    }

    /// Arial, the writer's own text (frame cells, tables).
    pub fn sans(bold: bool) -> Style {
        Style::new("Arial", bold, false)
    }

    fn face(&self) -> Face {
        coppercraft_shapes::ttf::face(&self.family, self.bold, self.italic)
    }

    /// The height of this face's capitals as a fraction of its em (OS/2, read where the canvas
    /// reads it): a text's anchor sits this far above the baseline per unit of anchor.
    pub fn cap_em(&self) -> f32 {
        coppercraft_shapes::ttf::em_metrics(&self.face()).cap as f32
    }
}

/// Where a link or bookmark goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Dest {
    /// A page (0 based) and optionally the point on it to bring to the top left of the window.
    Page { page: usize, at: Option<Xy> },
    Uri(String),
}

/// A clickable rectangle `(x0, y0, x1, y1)` on a page, in page units with Y up.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub rect: (f32, f32, f32, f32),
    pub to: Dest,
}

/// A hover note over a rectangle: a title (the designator or net name) and lines of text.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub rect: (f32, f32, f32, f32),
    pub title: String,
    pub text: String,
}

/// An entry of the reader's bookmark pane (PDF outline).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bookmark {
    pub title: String,
    pub page: usize,
    pub at: Option<Xy>,
    pub open: bool,
    pub children: Vec<Bookmark>,
}

#[derive(Debug, Clone)]
struct Image {
    w: u32,
    h: u32,
    rgb: Vec<u8>,
    alpha: Vec<u8>,
}

fn unpack(c: u32) -> (f32, f32, f32) {
    (((c >> 16) & 0xFF) as f32 / 255.0, ((c >> 8) & 0xFF) as f32 / 255.0, (c & 0xFF) as f32 / 255.0)
}

/// The width of `s` in Arial at `size` points.
pub fn text_width(s: &str, size: f32, bold: bool) -> f32 {
    text_width_in(s, size, &Style::sans(bold))
}

/// The width of `s` in `style` at `size` points.
pub fn text_width_in(s: &str, size: f32, style: &Style) -> f32 {
    let f = style.face();
    crate::pdffont::advance(f.data, s) / 1000.0 * size
}

/// A PDF name for a layer: letters and digits only.
fn layer_key(name: &str) -> String {
    format!("L_{}", name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect::<String>())
}

/// Encode ASCII as a literal PDF text string and other text as UTF-16BE with a byte-order mark.
fn pdf_string(s: &str) -> String {
    if !s.is_ascii() {
        let mut o = String::from("<FEFF");
        for u in s.encode_utf16() {
            let _ = write!(o, "{u:04X}");
        }
        o.push('>');
        return o;
    }
    let mut o = String::from("(");
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                o.push('\\');
                o.push(c);
            }
            ' '..='~' => o.push(c),
            '\n' => o.push_str("\\r"),
            _ => o.push('?'),
        }
    }
    o.push(')');
    o
}

/// The scale [`Page::place`] draws a `(w, h)` drawing at on a page of `size` with `margin` points
/// round it: `scale` if given, else as large as fits. The Print Preview calls this too.
pub fn place_scale(drawing: (f32, f32), size: (f32, f32), margin: f32, scale: Option<f32>) -> f32 {
    let room = ((size.0 - 2.0 * margin).max(1.0), (size.1 - 2.0 * margin).max(1.0));
    scale.unwrap_or_else(|| (room.0 / drawing.0.max(1.0)).min(room.1 / drawing.1.max(1.0)))
}

/// The grey a colour (0 to 1 each) becomes in the Gray colour set, or in Mono: anything but
/// near-white goes black. [`Page::recolour`] and the Print Preview both use this rule.
pub fn tone(r: f32, g: f32, b: f32, mono: bool) -> f32 {
    let l = 0.299 * r + 0.587 * g + 0.114 * b;
    if mono { if l > 0.92 { 1.0 } else { 0.0 } } else { l }
}

impl Page {
    pub fn new(size: (f32, f32)) -> Page {
        Page { width: size.0, height: size.1, ..Page::default() }
    }

    /// Everything drawn from here on belongs to the layer `name` (a reader can hide it); `None`
    /// is the page itself. Staying on the open layer writes nothing.
    pub fn layer(&mut self, name: Option<&'static str>) {
        if self.layer == name {
            return;
        }
        if self.layer.take().is_some() {
            self.content.push_str("EMC\n");
        }
        if let Some(n) = name {
            self.layers.insert(n);
            let _ = writeln!(self.content, "/OC /{} BDC", layer_key(n));
            self.layer = Some(n);
        }
    }

    /// The content stream, with any layer still open closed.
    fn finished(&self) -> String {
        if self.layer.is_some() { format!("{}EMC\n", self.content) } else { self.content.clone() }
    }

    /// Put the drawing on a page of `size`, centred inside `margin` points on every side: scaled
    /// by `scale` (1.0 is its own size), or as large as fits when `None`. Links and notes move with it.
    pub fn place(&mut self, size: (f32, f32), margin: f32, scale: Option<f32>) {
        let (w, h) = (self.width.max(1.0), self.height.max(1.0));
        let s = place_scale((w, h), size, margin, scale);
        let (tx, ty) = ((size.0 - w * s) / 2.0, (size.1 - h * s) / 2.0);
        self.content = format!("q {s:.5} 0 0 {s:.5} {tx:.2} {ty:.2} cm\n{}Q\n", self.content);
        let map = |r: (f32, f32, f32, f32)| (r.0 * s + tx, r.1 * s + ty, r.2 * s + tx, r.3 * s + ty);
        self.links.iter_mut().for_each(|l| l.rect = map(l.rect));
        self.notes.iter_mut().for_each(|n| n.rect = map(n.rect));
        (self.width, self.height) = size;
    }

    /// Rewrite every colour on the page: `gray` keeps its lightness, `mono` makes anything but
    /// near-white black.
    pub fn recolour(&mut self, mono: bool) {
        let lines: Vec<String> = self.content.split('\n').map(|line| {
            let mut t: Vec<String> = line.split(' ').map(String::from).collect();
            for i in 3..t.len() {
                if t[i] != "rg" && t[i] != "RG" {
                    continue;
                }
                let v: Vec<Option<f32>> = (i - 3..i).map(|j| t[j].parse().ok()).collect();
                if let [Some(r), Some(g), Some(b)] = v[..] {
                    let l = tone(r, g, b, mono);
                    for j in i - 3..i {
                        t[j] = format!("{l:.3}");
                    }
                }
            }
            t.join(" ")
        }).collect();
        self.content = lines.join("\n");
        for px in self.images.iter_mut().flat_map(|im| im.rgb.chunks_exact_mut(3)) {
            let [r, g, b] = [px[0], px[1], px[2]].map(|v| f32::from(v) / 255.0);
            px.fill((tone(r, g, b, mono) * 255.0).round() as u8);
        }
    }

    fn alpha(&mut self, a: u8) {
        if a < 255 {
            self.alphas.insert(a);
            let _ = write!(self.content, "/A{a} gs ");
        }
    }

    fn path(&mut self, sub: &[Xy], close: bool) {
        for (i, (x, y)) in sub.iter().enumerate() {
            let _ = write!(self.content, "{x:.2} {y:.2} {} ", if i == 0 { "m" } else { "l" });
        }
        if sub.len() == 1 {
            // A dot: a zero-length segment that round caps make visible.
            let _ = write!(self.content, "{:.2} {:.2} l ", sub[0].0 + 0.01, sub[0].1);
        }
        if close {
            self.content.push_str("h ");
        }
    }

    /// Stroke each of `paths` with round caps and joins.
    pub fn stroke(&mut self, paths: &[&[Xy]], close: bool, width: f32, colour: u32, alpha: u8) {
        if paths.iter().all(|p| p.is_empty()) {
            return;
        }
        let (r, g, b) = unpack(colour);
        let _ = write!(self.content, "q {r:.3} {g:.3} {b:.3} RG {width:.3} w 1 J 1 j ");
        self.alpha(alpha);
        for p in paths.iter().filter(|p| !p.is_empty()) {
            self.path(p, close);
        }
        self.content.push_str("S Q\n");
    }

    /// Fill `rings` together, even-odd (a ring inside another is a hole).
    pub fn fill(&mut self, rings: &[&[Xy]], colour: u32, alpha: u8) {
        if rings.iter().all(|p| p.len() < 3) {
            return;
        }
        let (r, g, b) = unpack(colour);
        let _ = write!(self.content, "q {r:.3} {g:.3} {b:.3} rg ");
        self.alpha(alpha);
        for p in rings.iter().filter(|p| p.len() >= 3) {
            self.path(p, true);
        }
        self.content.push_str("f* Q\n");
    }

    fn circle_path(&mut self, (x, y): Xy, r: f32) {
        // Four Bezier quarters.
        let k = 0.552_284_8 * r;
        let _ = write!(
            self.content,
            "{:.2} {y:.2} m {:.2} {:.2} {:.2} {:.2} {x:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {y:.2} c {:.2} {:.2} {:.2} {:.2} {x:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {y:.2} c h ",
            x + r,
            x + r,
            y + k,
            x + k,
            y + r,
            y + r,
            x - k,
            y + r,
            x - r,
            y + k,
            x - r,
            x - r,
            y - k,
            x - k,
            y - r,
            y - r,
            x + k,
            y - r,
            x + r,
            y - k,
            x + r
        );
    }

    pub fn disc(&mut self, c: Xy, r: f32, colour: u32, alpha: u8) {
        let (cr, cg, cb) = unpack(colour);
        let _ = write!(self.content, "q {cr:.3} {cg:.3} {cb:.3} rg ");
        self.alpha(alpha);
        self.circle_path(c, r);
        self.content.push_str("f Q\n");
    }

    pub fn ring(&mut self, c: Xy, r: f32, width: f32, colour: u32) {
        let (cr, cg, cb) = unpack(colour);
        let _ = write!(self.content, "q {cr:.3} {cg:.3} {cb:.3} RG {width:.3} w ");
        self.circle_path(c, r);
        self.content.push_str("S Q\n");
    }

    pub fn rect(&mut self, (x, y): Xy, (w, h): Xy, fill: Option<u32>, stroke: Option<(f32, u32)>) {
        let pts = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
        if let Some(c) = fill {
            self.fill(&[&pts], c, 255);
        }
        if let Some((width, c)) = stroke {
            let (r, g, b) = unpack(c);
            let _ = writeln!(self.content, "q {r:.3} {g:.3} {b:.3} RG {width:.3} w 0 J 0 j {x:.2} {y:.2} {w:.2} {h:.2} re S Q");
        }
    }

    pub fn line(&mut self, a: Xy, b: Xy, width: f32, colour: u32) {
        self.stroke(&[&[a, b]], false, width, colour, 255);
    }

    /// Arial text (Liberation Sans) with its baseline starting at `at`; `align` 0 left, 0.5 centred, 1 right.
    pub fn text(&mut self, at: Xy, size: f32, s: &str, colour: u32, bold: bool, align: f32) {
        self.text_in(at, size, s, colour, &Style::sans(bold), align);
    }

    /// Text in `style` with its baseline starting at `at`; `align` 0 left, 0.5 centred, 1 right.
    pub fn text_in(&mut self, at: Xy, size: f32, s: &str, colour: u32, style: &Style, align: f32) {
        let x = at.0 - align * text_width_in(s, size, style);
        self.show(s, size, colour, style, (1.0, 0.0), (x, at.1));
    }

    /// Arial text turned `angle` degrees anticlockwise about `at`; `anchor` is the fraction of
    /// its width and of its capital height that sits on `at` ((0, 0) the left end of the baseline).
    pub fn text_turned(&mut self, at: Xy, size: f32, s: &str, colour: u32, angle: f32, anchor: (f32, f32)) {
        self.text_turned_in(at, size, s, colour, &Style::sans(false), angle, anchor);
    }

    /// [`Page::text_turned`] in `style`.
    #[allow(clippy::too_many_arguments)]
    pub fn text_turned_in(&mut self, at: Xy, size: f32, s: &str, colour: u32, style: &Style, angle: f32, anchor: (f32, f32)) {
        // The anchor's height is a fraction of this face's capitals, as `ttf::placed` has it.
        let (dx, dy) = (-anchor.0 * text_width_in(s, size, style), -anchor.1 * size * style.cap_em());
        let snap = |v: f32| if v.abs() < 1e-6 { 0.0 } else { v };
        let (sn, cs) = angle.to_radians().sin_cos();
        let (sn, cs) = (snap(sn), snap(cs));
        let (x, y) = (at.0 + dx * cs - dy * sn, at.1 + dx * sn + dy * cs);
        self.show(s, size, colour, style, (cs, sn), (x, y));
    }

    /// Set `s` with its baseline starting at `at`, along the direction `(cos, sin)`. The text is
    /// CIDs pointing to glyphs in the face's subset. Missing bold and italic styles use an
    /// outline and a slant.
    fn show(&mut self, s: &str, size: f32, colour: u32, style: &Style, (cs, sn): (f32, f32), at: Xy) {
        let s: String = s.chars().filter(|c| *c != '\n' && *c != '\r').collect();
        if s.is_empty() {
            return;
        }
        let f = style.face();
        let (_, used) = self.fonts.entry(f.ps_name).or_insert_with(|| (f, BTreeSet::new()));
        used.extend(s.chars());
        let hex = font_cids(&f, |cids| {
            let mut hex = String::from("<");
            for character in s.chars() {
                let cid = cids.get(&character).map_or(0, |&(cid, _)| cid);
                let _ = write!(hex, "{cid:04X}");
            }
            hex.push('>');
            hex
        });
        let k = if f.synth_italic { 12.0f32.to_radians().tan() } else { 0.0 };
        let (r, g, b) = unpack(colour);
        let (x, y) = at;
        let tm = format!("{cs:.4} {sn:.4} {:.4} {:.4} {x:.2} {y:.2} Tm", k * cs - sn, k * sn + cs);
        if f.synth_bold {
            let _ = writeln!(self.content, "q {r:.3} {g:.3} {b:.3} RG {:.3} w 1 J 1 j BT {r:.3} {g:.3} {b:.3} rg 2 Tr /{} {size:.2} Tf {tm} {hex} Tj ET Q", size * 0.03, f.ps_name);
        } else {
            let _ = writeln!(self.content, "BT {r:.3} {g:.3} {b:.3} rg /{} {size:.2} Tf {tm} {hex} Tj ET", f.ps_name);
        }
    }

    /// A hover note over the rectangle with these corners (any order).
    pub fn note(&mut self, a: Xy, b: Xy, title: &str, text: &str) {
        let (left, bottom, right, top) = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
        let overlaps_link = |(x0, y0, x1, y1)| self.links.iter().any(|link| {
            let (l, b, r, t) = link.rect;
            x0 < r && l < x1 && y0 < t && b < y1
        });
        let mut rect = (left, bottom, right, top);
        if overlaps_link(rect) {
            // Readers may put the popup trigger above the link. Place it beside the link's hit area.
            let gap = 0.5;
            let width = 4.0;
            let candidates = [
                (right + gap, bottom, right + gap + width, top),
                (left - gap - width, bottom, left - gap, top),
                (left, top + gap, right, top + gap + width),
                (left, bottom - gap - width, right, bottom - gap),
            ];
            let Some(next) = candidates.into_iter().find(|&(x0, y0, x1, y1)| {
                x0 >= 0.0 && y0 >= 0.0 && x1 <= self.width && y1 <= self.height
                    && !overlaps_link((x0, y0, x1, y1))
            }) else { return };
            rect = next;
        }
        self.notes.push(Note { rect, title: title.into(), text: text.into() });
    }

    /// A clickable rectangle (corners in any order) that jumps to `to`.
    pub fn link(&mut self, a: Xy, b: Xy, to: Dest) {
        self.links.push(Link { rect: (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)), to });
    }

    /// A PNG in the box at `at` (bottom-left) of `size`: fitted and centred when `keep_aspect`,
    /// else stretched to fill it.
    pub fn png_box(&mut self, png: &[u8], at: Xy, size: Xy, keep_aspect: bool) -> bool {
        let Ok(pm) = tiny_skia::Pixmap::decode_png(png) else { return false };
        let (w, h) = (pm.width(), pm.height());
        let (mut rgb, mut alpha) = (Vec::with_capacity((w * h * 3) as usize), Vec::with_capacity((w * h) as usize));
        for px in pm.pixels() {
            let c = px.demultiply();
            rgb.extend([c.red(), c.green(), c.blue()]);
            alpha.push(c.alpha());
        }
        let k = (size.0 / w as f32).min(size.1 / h as f32);
        let (dw, dh) = if keep_aspect { (w as f32 * k, h as f32 * k) } else { size };
        let (x, y) = (at.0 + (size.0 - dw) / 2.0, at.1 + (size.1 - dh) / 2.0);
        let _ = writeln!(self.content, "q {dw:.3} 0 0 {dh:.3} {x:.2} {y:.2} cm /Im{} Do Q", self.images.len());
        self.images.push(Image { w, h, rgb, alpha });
        true
    }

    /// Arial text turned 90 degrees anticlockwise, reading up the page.
    pub fn text_up(&mut self, at: Xy, size: f32, s: &str, colour: u32, align: f32) {
        let y = at.1 - align * text_width(s, size, false);
        self.show(s, size, colour, &Style::sans(false), (0.0, 1.0), (at.0, y));
    }
}

/// A ToUnicode CMap mapping each CID to the character actually placed in the PDF.
fn to_unicode(name: &str, map: &[(u16, char)]) -> String {
    let mut o = format!("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /{name}-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
    for chunk in map.chunks(100) {
        let _ = writeln!(o, "{} beginbfchar", chunk.len());
        for (g, c) in chunk {
            let mut u = [0u16; 2];
            let units: String = c.encode_utf16(&mut u).iter().map(|x| format!("{x:04X}")).collect();
            let _ = writeln!(o, "<{g:04X}> <{units}>");
        }
        o.push_str("endbfchar\n");
    }
    o.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    o
}

fn deflate(b: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
    let _ = e.write_all(b);
    e.finish().unwrap_or_default()
}

/// The file as text with its compressed page streams inflated, for reading what a page says.
pub fn text(pdf: &[u8]) -> String {
    use std::io::Read;
    let key: &[u8] = b"/Filter /FlateDecode >>\nstream\n";
    let mut out = vec![];
    let mut at = 0;
    while let Some(i) = pdf[at..].windows(key.len()).position(|w| w == key) {
        let head = at + i;
        let start = head + key.len();
        // `/Length n` sits just before the filter.
        let dict_start = pdf[..head].windows(2).rposition(|w| w == b"<<").unwrap_or(0);
        let len: usize = String::from_utf8_lossy(&pdf[dict_start..head]).split("/Length ").nth(1).and_then(|r| r.split_whitespace().next()).and_then(|n| n.parse().ok()).unwrap_or(0);
        out.extend_from_slice(&pdf[at..start]);
        let mut inflated = vec![];
        let _ = flate2::read::ZlibDecoder::new(&pdf[start..(start + len).min(pdf.len())]).read_to_end(&mut inflated);
        out.extend_from_slice(&inflated);
        at = start + len;
    }
    out.extend_from_slice(&pdf[at..]);
    shown(&String::from_utf8_lossy(&out))
}

/// Read text in inflated page streams using the document's ToUnicode maps.
fn shown(content: &str) -> String {
    let mut maps: BTreeMap<&str, BTreeMap<u16, char>> = BTreeMap::new();
    for section in content.split("\nbegincmap\n").skip(1) {
        let Some(cmap) = section.split_once("\nendcmap").map(|(cmap, _)| cmap) else { continue };
        let Some(name) = cmap.lines()
            .find_map(|line| line.strip_prefix("/CMapName /")?.strip_suffix("-UCS def"))
        else { continue };
        let map = maps.entry(name).or_default();
        let mut in_pairs = false;
        for line in cmap.lines() {
            if line.ends_with(" beginbfchar") {
                in_pairs = true;
            } else if line == "endbfchar" {
                in_pairs = false;
            } else if in_pairs && let Some((cid, utf16)) = line.split_once("> <") {
                let Ok(cid) = u16::from_str_radix(cid.trim_start_matches('<'), 16) else { continue };
                let units = utf16.trim_end_matches('>').as_bytes().chunks_exact(4)
                    .filter_map(|unit| u16::from_str_radix(std::str::from_utf8(unit).ok()?, 16).ok());
                if let Some(Ok(character)) = char::decode_utf16(units).next() {
                    map.insert(cid, character);
                }
            }
        }
    }
    let mut out = String::new();
    for line in content.split_inclusive('\n') {
        let (Some(tf), Some(tj)) = (line.find(" Tf "), line.find("> Tj")) else {
            out.push_str(line);
            continue;
        };
        let (Some(name_at), Some(open)) = (line[..tf].rfind('/'), line[..tj].rfind('<')) else {
            out.push_str(line);
            continue;
        };
        let name = line[name_at + 1..].split(' ').next().unwrap_or("");
        let Some(map) = maps.get(name) else {
            out.push_str(line);
            continue;
        };
        let hex = &line[open + 1..tj];
        let mut text = String::from("(");
        for g in hex.as_bytes().chunks(4).filter_map(|c| u16::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()) {
            match map.get(&g) {
                Some(c @ ('(' | ')' | '\\')) => {
                    text.push('\\');
                    text.push(*c);
                }
                Some(c) => text.push(*c),
                None => text.push('?'),
            }
        }
        text.push(')');
        out.push_str(&line[..open]);
        out.push_str(&text);
        out.push_str(&line[tj + 1..]);
    }
    out
}

/// A PDF document: pages in order, plus the title its readers show.
#[derive(Debug, Clone, Default)]
pub struct Doc {
    pub title: String,
    pub pages: Vec<Page>,
    /// The bookmark pane; empty for none.
    pub outline: Vec<Bookmark>,
}

fn dest(d: &Dest, page_obj: &dyn Fn(usize) -> usize) -> String {
    match d {
        Dest::Page { page, at: Some((x, y)) } => format!("[{} 0 R /XYZ {x:.2} {y:.2} null]", page_obj(*page)),
        Dest::Page { page, at: None } => format!("[{} 0 R /Fit]", page_obj(*page)),
        Dest::Uri(_) => String::new(),
    }
}

fn outline_size(items: &[Bookmark]) -> usize {
    items.iter().map(|b| 1 + outline_size(&b.children)).sum()
}

/// Items visible when `items`' parent is open.
fn outline_visible(items: &[Bookmark]) -> usize {
    items.iter().map(|b| 1 + if b.open { outline_visible(&b.children) } else { 0 }).sum()
}

/// The outline item objects for `items` under object `parent`, numbered from `first` in pre-order.
fn outline_items(items: &[Bookmark], parent: usize, first: usize, page_obj: &dyn Fn(usize) -> usize, out: &mut Vec<String>) {
    let mut nums = vec![];
    let mut at = first;
    for b in items {
        nums.push(at);
        at += 1 + outline_size(&b.children);
    }
    for (k, b) in items.iter().enumerate() {
        let me = nums[k];
        let mut o = format!("<< /Title {} /Parent {parent} 0 R /Dest {}", pdf_string(&b.title), dest(&Dest::Page { page: b.page, at: b.at }, page_obj));
        if k > 0 {
            let _ = write!(o, " /Prev {} 0 R", nums[k - 1]);
        }
        if k + 1 < items.len() {
            let _ = write!(o, " /Next {} 0 R", nums[k + 1]);
        }
        if !b.children.is_empty() {
            let kids = outline_size(&b.children);
            let last = me + 1 + (kids - 1 - outline_size(&b.children[b.children.len() - 1].children));
            let vis = outline_visible(&b.children) as i64;
            let _ = write!(o, " /First {} 0 R /Last {last} 0 R /Count {}", me + 1, if b.open { vis } else { -vis });
        }
        o.push_str(" >>");
        out.push(o);
        outline_items(&b.children, me, me + 1, page_obj, out);
    }
}

impl Doc {
    pub fn new(title: &str) -> Doc {
        Doc { title: title.into(), pages: vec![], outline: vec![] }
    }

    /// The file's bytes: PDF 1.5, page streams compressed, with a cross-reference table.
    pub fn to_bytes(&self) -> Vec<u8> {
        // Objects: 1 catalog, 2 page tree, 3 the fonts' resource dictionary, 4 the procedure sets,
        // 5 info, then a page and its content each, then each picture and its soft mask, the
        // annotations and bookmarks, and last each font (six objects).
        let n = self.pages.len();
        let mut objs: Vec<String> = vec![];
        // Binary streams by object index: the dictionary is in `objs`, the bytes are written after it.
        let mut bin: std::collections::BTreeMap<usize, Vec<u8>> = Default::default();
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 6 + 2 * i)).collect();
        let page_obj = |i: usize| 6 + 2 * i;
        let n_images: usize = self.pages.iter().map(|p| p.images.len() * 2).sum();
        let n_links: usize = self.pages.iter().map(|p| p.links.len() + p.notes.len()).sum();
        let outline_root = 6 + 2 * n + n_images + n_links;
        // Layers (optional content groups) follow the bookmarks; each is a toggle in the reader.
        let layer_names: BTreeSet<&'static str> = self.pages.iter().flat_map(|p| p.layers.iter().copied()).collect();
        let ocg_base = outline_root + if self.outline.is_empty() { 0 } else { outline_size(&self.outline) + 1 };
        let ocg_ref = |name: &str| ocg_base + layer_names.iter().position(|l| *l == name).expect("a used layer");
        let oc = if layer_names.is_empty() {
            String::new()
        } else {
            let all: String = (0..layer_names.len()).map(|i| format!("{} 0 R ", ocg_base + i)).collect();
            format!(" /OCProperties << /OCGs [{all}] /D << /Order [{all}] /ON [{all}] >> >>")
        };
        if self.outline.is_empty() {
            objs.push(format!("<< /Type /Catalog /Pages 2 0 R{oc} >>"));
        } else {
            objs.push(format!("<< /Type /Catalog /Pages 2 0 R /Outlines {outline_root} 0 R /PageMode /UseOutlines{oc} >>"));
        }
        objs.push(format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")));
        // The font dictionary is filled in once the font objects after the rest are numbered.
        objs.push(String::new());
        objs.push("[/PDF /Text /ImageC]".into());
        objs.push(format!("<< /Title {} /Producer (CopperCraft) >>", pdf_string(&self.title)));
        let mut next_image = 6 + 2 * n;
        let mut images = vec![];
        let mut annots = vec![];
        let mut next_annot = 6 + 2 * n + n_images;
        for (i, p) in self.pages.iter().enumerate() {
            let mut xobjects = String::new();
            for (k, im) in p.images.iter().enumerate() {
                let _ = write!(xobjects, "/Im{k} {next_image} 0 R ");
                let (rgb, alpha) = (deflate(&im.rgb), deflate(&im.alpha));
                bin.insert(next_image - 1, rgb.clone());
                bin.insert(next_image, alpha.clone());
                images.push(format!("<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask {} 0 R /Filter /FlateDecode /Length {} >>", im.w, im.h, next_image + 1, rgb.len()));
                images.push(format!("<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>", im.w, im.h, alpha.len()));
                next_image += 2;
            }
            let gs: String = p.alphas.iter().map(|a| format!("/A{a} << /CA {0:.3} /ca {0:.3} >> ", f32::from(*a) / 255.0)).collect();
            let mut refs = String::new();
            for l in &p.links {
                let target = match &l.to {
                    Dest::Uri(u) => format!("/A << /S /URI /URI {} >>", pdf_string(u)),
                    d => format!("/Dest {}", dest(d, &page_obj)),
                };
                annots.push(format!("<< /Type /Annot /Subtype /Link /Rect [{:.2} {:.2} {:.2} {:.2}] /Border [0 0 0] {target} >>", l.rect.0, l.rect.1, l.rect.2, l.rect.3));
                let _ = write!(refs, "{next_annot} 0 R ");
                next_annot += 1;
            }
            for n in &p.notes {
                annots.push(format!("<< /Type /Annot /Subtype /Square /Rect [{:.2} {:.2} {:.2} {:.2}] /T {} /Contents {} /C [] /BS << /W 0 >> /F 4 >>", n.rect.0, n.rect.1, n.rect.2, n.rect.3, pdf_string(&n.title), pdf_string(&n.text)));
                let _ = write!(refs, "{next_annot} 0 R ");
                next_annot += 1;
            }
            let props: String = p.layers.iter().map(|l| format!("/{} {} 0 R ", layer_key(l), ocg_ref(l))).collect();
            let props = if props.is_empty() { String::new() } else { format!(" /Properties << {props}>>") };
            let annots_key = if refs.is_empty() { String::new() } else { format!(" /Annots [{refs}]") };
            objs.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /Font 3 0 R /ProcSet 4 0 R /ExtGState << {gs}>> /XObject << {xobjects}>>{props} >> /Contents {} 0 R{annots_key} >>",
                p.width,
                p.height,
                7 + 2 * i
            ));
            let packed = deflate(format!("{}\n", p.finished()).as_bytes());
            bin.insert(objs.len(), packed.clone());
            objs.push(format!("<< /Length {} /Filter /FlateDecode >>", packed.len()));
        }
        objs.extend(images);
        objs.extend(annots);
        if !self.outline.is_empty() {
            let root = objs.len() + 1;
            debug_assert_eq!(root, outline_root);
            let last = root + 1 + (outline_size(&self.outline) - 1 - outline_size(&self.outline[self.outline.len() - 1].children));
            objs.push(format!("<< /Type /Outlines /First {} 0 R /Last {last} 0 R /Count {} >>", root + 1, outline_visible(&self.outline)));
            outline_items(&self.outline, root, root + 1, &page_obj, &mut objs);
        }
        for l in &layer_names {
            objs.push(format!("<< /Type /OCG /Name {} >>", pdf_string(l)));
        }
        // The fonts: each face's subset holds every character any page set in it.
        let mut used: BTreeMap<&'static str, (Face, BTreeSet<char>)> = BTreeMap::new();
        for p in &self.pages {
            for (name, (f, chars)) in &p.fonts {
                used.entry(name).or_insert_with(|| (*f, BTreeSet::new())).1.extend(chars);
            }
        }
        let mut fonts = String::from("<< ");
        for (j, (name, (face, chars))) in used.iter().enumerate() {
            let mut chars = chars.clone();
            chars.insert(' ');
            let Some(e) = crate::pdffont::subset(face.data, &chars) else { continue };
            let t0 = objs.len() + 1;
            let base = format!("CCSU{}{}+{name}", (b'A' + (j / 26 % 26) as u8) as char, (b'A' + (j % 26) as u8) as char);
            let _ = write!(fonts, "/{name} {t0} 0 R ");
            let entries = font_cids(face, |cids| {
                chars.iter().filter_map(|character| {
                    let &(cid, glyph) = cids.get(character)?;
                    Some((cid, glyph, *character))
                }).collect::<Vec<_>>()
            });
            let largest_cid = entries.last().map_or(0, |&(cid, _, _)| cid);
            let mut gids = vec![0; 2 * (usize::from(largest_cid) + 1)];
            let mut unicode = Vec::with_capacity(entries.len());
            let mut widths = format!("0 [{}]", e.widths[0].1);
            for (cid, glyph, character) in entries {
                let start = 2 * usize::from(cid);
                gids[start..start + 2].copy_from_slice(&glyph.to_be_bytes());
                let width = e.widths.binary_search_by_key(&glyph, |&(gid, _)| gid)
                    .map_or(e.widths[0].1, |index| e.widths[index].1);
                let _ = write!(widths, " {cid} [{width}]");
                unicode.push((cid, character));
            }
            let metrics = coppercraft_shapes::ttf::em_metrics(face);
            let font_unit = |em: f64| (em * 1000.0).round() as i32;
            let italic = name.contains("Italic");
            let flags = 32 + if face.family == "Liberation Serif" { 2 } else { 0 } + if italic { 64 } else { 0 };
            objs.push(format!("<< /Type /Font /Subtype /Type0 /BaseFont /{base} /Encoding /Identity-H /DescendantFonts [{} 0 R] /ToUnicode {} 0 R >>", t0 + 1, t0 + 4));
            objs.push(format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{base} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {} 0 R /DW 1000 /W [{widths}] /CIDToGIDMap {} 0 R >>", t0 + 2, t0 + 5));
            objs.push(format!("<< /Type /FontDescriptor /FontName /{base} /Flags {flags} /FontBBox [{} {} {} {}] /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV {} /FontFile2 {} 0 R >>", e.bbox[0], e.bbox[1], e.bbox[2], e.bbox[3], if italic { -12 } else { 0 }, font_unit(metrics.ascender), font_unit(metrics.descender), font_unit(metrics.cap), if name.contains("Bold") { 140 } else { 80 }, t0 + 3));
            let packed = deflate(&e.file);
            bin.insert(objs.len(), packed.clone());
            objs.push(format!("<< /Length {} /Length1 {} /Filter /FlateDecode >>", packed.len(), e.file.len()));
            let map = deflate(to_unicode(name, &unicode).as_bytes());
            bin.insert(objs.len(), map.clone());
            objs.push(format!("<< /Length {} /Filter /FlateDecode >>", map.len()));
            let gids = deflate(&gids);
            bin.insert(objs.len(), gids.clone());
            objs.push(format!("<< /Length {} /Filter /FlateDecode >>", gids.len()));
        }
        fonts.push_str(">>");
        objs[2] = fonts;
        let mut out = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = vec![];
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}", i + 1).as_bytes());
            if let Some(b) = bin.get(&i) {
                out.extend_from_slice(b"\nstream\n");
                out.extend_from_slice(b);
                out.extend_from_slice(b"\nendstream");
            }
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        let mut t = format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
        for o in offsets {
            let _ = writeln!(t, "{o:010} 00000 n ");
        }
        let _ = write!(t, "trailer\n<< /Size {} /Root 1 0 R /Info 5 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1);
        out.extend_from_slice(t.as_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turned_text_sits_on_its_anchor() {
        let mut p = Page::new(A4_PORTRAIT);
        // Turned a quarter, centred on its capitals: the baseline starts half a cap height to the
        // right of the point and half the width below it.
        p.text_turned((100.0, 100.0), 10.0, "AB", 0, 90.0, (0.5, 0.5));
        let w = text_width("AB", 10.0, false);
        let want = format!("0.0000 1.0000 -1.0000 0.0000 {:.2} {:.2} Tm", 100.0 + 5.0 * Style::sans(false).cap_em(), 100.0 - w / 2.0);
        assert!(p.content.contains(&want), "{}", p.content);
    }

    #[test]
    fn layers_are_optional_content_groups_a_reader_can_hide() {
        let mut d = Doc::new("Layers");
        let mut p = Page::new(A4_PORTRAIT);
        p.layer(Some("Wires"));
        p.stroke(&[&[(0.0, 0.0), (10.0, 0.0)]], false, 1.0, 0, 255);
        p.layer(Some("Net Labels"));
        p.layer(None);
        d.pages.push(p);
        let s = String::from_utf8_lossy(&d.to_bytes()).to_string();
        assert!(s.contains("/OCProperties") && s.contains("/Type /OCG /Name (Wires)") && s.contains("/Type /OCG /Name (Net Labels)"), "{s}");
        assert!(s.contains("/Properties << /L_Net_Labels") && s.contains("/L_Wires"), "{s}");
    }

    #[test]
    fn bookmarks_and_links_are_outline_and_annotation_objects() {
        let mut d = Doc::new("Nav");
        let mut p0 = Page::new(A4_PORTRAIT);
        p0.link((50.0, 60.0), (10.0, 20.0), Dest::Page { page: 1, at: Some((5.0, 700.0)) });
        p0.link((0.0, 0.0), (1.0, 1.0), Dest::Uri("https://example.com".into()));
        d.pages.push(p0);
        d.pages.push(Page::new(A4_PORTRAIT));
        let leaf = |t: &str, page| Bookmark { title: t.into(), page, ..Default::default() };
        d.outline = vec![Bookmark { title: "Top".into(), open: true, children: vec![leaf("Child", 1), leaf("Other", 1)], ..Default::default() }, leaf("Second", 1)];
        let s = String::from_utf8_lossy(&d.to_bytes()).to_string();
        // Objects: 1-5 fixed, 6 7 page 0, 8 9 page 1, 10 11 links, 12 outline root, 13.. items.
        assert!(s.contains("/Outlines 12 0 R /PageMode /UseOutlines"), "{s}");
        assert!(s.contains("/Annots [10 0 R 11 0 R ]"), "{s}");
        assert!(s.contains("/Rect [10.00 20.00 50.00 60.00] /Border [0 0 0] /Dest [8 0 R /XYZ 5.00 700.00 null]"), "{s}");
        assert!(s.contains("/A << /S /URI /URI (https://example.com) >>"));
        assert!(s.contains("<< /Type /Outlines /First 13 0 R /Last 16 0 R /Count 4 >>"), "{s}");
        assert!(s.contains("/Title (Top) /Parent 12 0 R /Dest [6 0 R /Fit] /Next 16 0 R /First 14 0 R /Last 15 0 R /Count 2 >>"), "{s}");
        assert!(s.contains("/Title (Child) /Parent 13 0 R /Dest [8 0 R /Fit] /Next 15 0 R >>"), "{s}");
        assert!(s.contains("/Title (Second) /Parent 12 0 R /Dest [8 0 R /Fit] /Prev 13 0 R >>"), "{s}");
    }

    #[test]
    fn pictures_are_image_objects_with_soft_masks() {
        let mut pm = tiny_skia::Pixmap::new(3, 2).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        let png = pm.encode_png().unwrap();
        let mut p = Page::new(A4_PORTRAIT);
        assert!(!p.png_box(b"not a png", (0.0, 0.0), (10.0, 10.0), true));
        // 3 x 2 into a 30 x 30 box: 30 wide, 20 high, centred.
        assert!(p.png_box(&png, (10.0, 10.0), (30.0, 30.0), true));
        assert!(p.content.contains("q 30.000 0 0 20.000 10.00 15.00 cm /Im0 Do Q"), "{}", p.content);
        let mut d = Doc::new("Logo");
        d.pages.push(p);
        let bytes = d.to_bytes();
        let s = String::from_utf8_lossy(&bytes).to_string();
        assert!(s.contains("/XObject << /Im0 8 0 R >>") && s.contains("/Width 3 /Height 2") && s.contains("/SMask 9 0 R"), "{s}");
        let red = deflate(&[255, 0, 0].repeat(6));
        assert!(bytes.windows(red.len()).any(|w| w == red), "the pixels, deflated");
    }

    #[test]
    fn a_page_makes_a_well_formed_file() {
        let mut d = Doc::new("Test (1)");
        let mut p = Page::new(A4_PORTRAIT);
        p.stroke(&[&[(10.0, 10.0), (100.0, 100.0)]], false, 1.0, 0xFF0000, 128);
        p.text((50.0, 50.0), 12.0, "R1 10kΩ (1%)", 0, true, 0.5);
        p.disc((200.0, 200.0), 5.0, 0x00FF00, 255);
        d.pages.push(p);
        let b = d.to_bytes();
        let s = String::from_utf8_lossy(&b);
        assert!(s.starts_with("%PDF-1.5") && s.ends_with("%%EOF\n"));
        let s = text(&b);
        assert!(s.contains("/A128 << /CA 0.502") && (s.contains("/LiberationSans-Bold ") || s.contains("/Arial-BoldMT ")) && s.contains("/Subtype /Type0"), "{s}");
        // The xref offsets point at their objects.
        let xref: usize = s.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        assert!(b[xref..].starts_with(b"xref"));
        let tail = String::from_utf8_lossy(&b[xref..]);
        let first: usize = tail.lines().nth(3).unwrap()[..10].parse().unwrap();
        assert!(b[first..].starts_with(b"1 0 obj"));
    }

    /// The ToUnicode map of the first font in `pdf`: glyph id to text, for each `bfchar` pair.
    fn unicode_map(pdf: &[u8]) -> std::collections::BTreeMap<u16, String> {
        let text = text(pdf);
        let at = text.find("beginbfchar").expect("a ToUnicode map");
        let mut map = std::collections::BTreeMap::new();
        let end = text[at..].find("endcmap").expect("a whole map") + at;
        for line in text[at..end].lines().filter(|l| l.starts_with('<')) {
            let (g, u) = line.split_once(' ').unwrap();
            let units: Vec<u16> = u.trim_matches(|c| c == '<' || c == '>').as_bytes().chunks(4).map(|c| u16::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap()).collect();
            map.insert(u16::from_str_radix(g.trim_matches(|c| c == '<' || c == '>'), 16).unwrap(), String::from_utf16(&units).unwrap());
        }
        map
    }

    #[test]
    fn text_outside_ascii_maps_back_through_tounicode() {
        let mut d = Doc::new("Unicode");
        let mut p = Page::new(A4_PORTRAIT);
        let times = Style::new("Times New Roman", false, false);
        p.text_in((50.0, 50.0), 10.0, "10 k\u{3a9} \u{b1}5% 25\u{b0}C 4.7 \u{b5}F", 0, &times, 0.0);
        d.pages.push(p);
        let b = d.to_bytes();
        let map = unicode_map(&b);
        font_cids(&times.face(), |cids| {
            for c in ['\u{3a9}', '\u{b1}', '\u{b0}', '\u{b5}', 'k', '1'] {
                let (cid, _) = cids[&c];
                assert_eq!(map.get(&cid).map(String::as_str), Some(c.to_string().as_str()), "{c:?} copies as itself");
            }
        });
        // The page shows the glyph ids, in the face the sheet named (Times is Liberation Serif).
        let s = text(&b);
        assert!((s.contains("/LiberationSerif ") || s.contains("/TimesNewRomanPSMT ")) && s.contains("(10 k\u{3a9} \u{b1}5% 25\u{b0}C 4.7 \u{b5}F) Tj"), "{s}");
        assert!(!s.contains("Helvetica"));
    }

    #[test]
    fn characters_sharing_a_glyph_keep_their_own_pdf_mapping() {
        let style = Style::new("Inter", false, false);
        let source = "Ω Ω";
        font_cids(&style.face(), |cids| {
            assert_eq!(cids[&'Ω'].1, cids[&'Ω'].1);
            assert_ne!(cids[&'Ω'].0, cids[&'Ω'].0);
        });
        let mut doc = Doc::new("Shared glyph");
        let mut page = Page::new(A4_PORTRAIT);
        page.text_in((50.0, 50.0), 10.0, source, 0, &style, 0.0);
        doc.pages.push(page);
        let bytes = doc.to_bytes();
        let map = unicode_map(&bytes);
        font_cids(&style.face(), |cids| {
            assert_eq!(map[&cids[&'Ω'].0], "Ω");
            assert_eq!(map[&cids[&'Ω'].0], "Ω");
        });
        assert!(text(&bytes).contains("(Ω Ω) Tj"));
    }

    #[test]
    fn hover_note_text_keeps_unicode_when_written() {
        let mut doc = Doc::new("Notes");
        let mut page = Page::new(A4_PORTRAIT);
        page.note((10.0, 10.0), (25.0, 30.0), "Ω", "é😀");
        doc.pages.push(page);
        let pdf = text(&doc.to_bytes());
        assert!(pdf.contains("/T <FEFF03A9> /Contents <FEFF00E9D83DDE00>"));
    }

    #[test]
    fn each_text_draws_in_its_own_face_with_real_bold_and_italic() {
        let mut p = Page::new(A4_PORTRAIT);
        p.text_in((0.0, 0.0), 10.0, "A", 0, &Style::new("Liberation Serif", true, true), 0.0);
        p.text_in((0.0, 0.0), 10.0, "A", 0, &Style::new("Liberation Sans", true, false), 0.0);
        p.text_in((0.0, 0.0), 10.0, "A", 0, &Style::new("Courier New", true, false), 0.0);
        assert!(p.content.contains("/LiberationSerif-BoldItalic ") && p.content.contains("/LiberationSans-Bold "), "{}", p.content);
        // The real faces need no outline or slant; a face the bundle lacks (mono bold) is emboldened.
        let lines: Vec<&str> = p.content.lines().collect();
        assert!(!lines[0].contains("2 Tr") && lines[0].contains("1.0000 0.0000 0.0000 1.0000 "), "{}", lines[0]);
        assert!(!lines[1].contains("2 Tr"));
        assert!(lines[2].contains("2 Tr"), "{}", lines[2]);
        assert!(text_width_in("Wide", 10.0, &Style::new("Times New Roman", false, false)) < text_width_in("Wide", 10.0, &Style::new("Arial", false, false)));
    }

    #[test]
    fn anchored_text_sits_on_the_baseline_its_face_predicts() {
        // Capitals centred (anchor y 0.5) on y = 100: the baseline lies half a capital height
        // below, and Times' capitals are not Arial's.
        for family in ["Times New Roman", "Arial"] {
            let style = Style::new(family, false, false);
            let m = coppercraft_shapes::ttf::em_metrics(&coppercraft_shapes::ttf::face(family, false, false));
            let mut p = Page::new(A4_PORTRAIT);
            p.text_turned_in((50.0, 100.0), 20.0, "H", 0, &style, 0.0, (0.0, 0.5));
            let want = 100.0 - 0.5 * 20.0 * m.cap as f32;
            let tm = p.content.lines().next().unwrap().split(" Tm").next().unwrap().rsplit(' ').next().unwrap().to_string();
            assert!((tm.parse::<f32>().unwrap() - want).abs() < 0.006, "{family}: baseline {tm}, want {want:.2}");
            let mut document = Doc::new("Font metrics");
            document.pages.push(p);
            let pdf = String::from_utf8_lossy(&document.to_bytes()).into_owned();
            let descriptor = format!("/Ascent {:.0} /Descent {:.0} /CapHeight {:.0}",
                m.ascender * 1000.0, m.descender * 1000.0, m.cap * 1000.0);
            assert!(pdf.contains(&descriptor), "{family}: missing {descriptor}");
        }
        let (t, a) = (Style::new("Times New Roman", false, false).cap_em(), Style::sans(false).cap_em());
        assert!((t - a).abs() > 0.01, "Times and Arial capitals differ: {t} vs {a}");
    }
}
