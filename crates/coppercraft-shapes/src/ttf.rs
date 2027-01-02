//! TrueType board text: glyph outlines from the bundled OFL fonts, flattened and resolved into
//! filled polygons (outline plus holes), in board nanometres.
//!
//! As in Altium, a TrueType text's height is the font's whole cell, ascender to descender, so
//! its capitals stand lower than a Stroke text of the same height, and its anchor is the lower
//! left corner of that cell (descenders sit on it, they do not hang below).

use coppercraft_geom::{Coord, Point, Polygon, Rect, pt};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::point::IntPoint;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// The bundled families, in the order the font picker lists them. An unknown family draws in
/// the first. Liberation Sans and Liberation Serif have Arial's and Times New Roman's metrics, so
/// text imported from those keeps its width.
pub use coppercraft_model::pcb::FONT_FAMILIES as FAMILIES;

static INTER: &[u8] = include_bytes!("../fonts/Inter-Regular.ttf");
static INTER_BOLD: &[u8] = include_bytes!("../fonts/Inter-Bold.ttf");
static MONO: &[u8] = include_bytes!("../fonts/JetBrainsMono-Regular.ttf");
static SANS: [&[u8]; 4] = [
    include_bytes!("../fonts/LiberationSans-Regular.ttf"),
    include_bytes!("../fonts/LiberationSans-Bold.ttf"),
    include_bytes!("../fonts/LiberationSans-Italic.ttf"),
    include_bytes!("../fonts/LiberationSans-BoldItalic.ttf"),
];
static SERIF: [&[u8]; 4] = [
    include_bytes!("../fonts/LiberationSerif-Regular.ttf"),
    include_bytes!("../fonts/LiberationSerif-Bold.ttf"),
    include_bytes!("../fonts/LiberationSerif-Italic.ttf"),
    include_bytes!("../fonts/LiberationSerif-BoldItalic.ttf"),
];

/// A family's regular face and, where it has one, its bold: PostScript name and file.
type Faces = ((&'static str, &'static [u8]), Option<(&'static str, &'static [u8])>);

/// The families after the first four, in the order of [`FAMILIES`]. None has an italic face here.
static MORE: [Faces; FAMILIES.len() - 4] = [
    (("ArchitectsDaughter-Regular", include_bytes!("../fonts/ArchitectsDaughter-Regular.ttf")), None),
    (("Audiowide-Regular", include_bytes!("../fonts/Audiowide-Regular.ttf")), None),
    (("Barlow-Regular", include_bytes!("../fonts/Barlow-Regular.ttf")), Some(("Barlow-Bold", include_bytes!("../fonts/Barlow-Bold.ttf")))),
    (("BarlowCondensed-Regular", include_bytes!("../fonts/BarlowCondensed-Regular.ttf")), Some(("BarlowCondensed-Bold", include_bytes!("../fonts/BarlowCondensed-Bold.ttf")))),
    (("BebasNeue-Regular", include_bytes!("../fonts/BebasNeue-Regular.ttf")), None),
    (("BlackOpsOne-Regular", include_bytes!("../fonts/BlackOpsOne-Regular.ttf")), None),
    (("ComicNeue-Regular", include_bytes!("../fonts/ComicNeue-Regular.ttf")), Some(("ComicNeue-Bold", include_bytes!("../fonts/ComicNeue-Bold.ttf")))),
    (("CourierPrime-Regular", include_bytes!("../fonts/CourierPrime-Regular.ttf")), Some(("CourierPrime-Bold", include_bytes!("../fonts/CourierPrime-Bold.ttf")))),
    (("EBGaramond-Regular", include_bytes!("../fonts/EBGaramond-Regular.ttf")), Some(("EBGaramond-Bold", include_bytes!("../fonts/EBGaramond-Bold.ttf")))),
    (("Electrolize-Regular", include_bytes!("../fonts/Electrolize-Regular.ttf")), None),
    (("Exo2-Regular", include_bytes!("../fonts/Exo2-Regular.ttf")), Some(("Exo2-Bold", include_bytes!("../fonts/Exo2-Bold.ttf")))),
    (("FiraCode-Regular", include_bytes!("../fonts/FiraCode-Regular.ttf")), Some(("FiraCode-Bold", include_bytes!("../fonts/FiraCode-Bold.ttf")))),
    (("FiraSans-Regular", include_bytes!("../fonts/FiraSans-Regular.ttf")), Some(("FiraSans-Bold", include_bytes!("../fonts/FiraSans-Bold.ttf")))),
    (("IBMPlexMono-Regular", include_bytes!("../fonts/IBMPlexMono-Regular.ttf")), Some(("IBMPlexMono-Bold", include_bytes!("../fonts/IBMPlexMono-Bold.ttf")))),
    (("Michroma-Regular", include_bytes!("../fonts/Michroma-Regular.ttf")), None),
    (("Montserrat-Regular", include_bytes!("../fonts/Montserrat-Regular.ttf")), Some(("Montserrat-Bold", include_bytes!("../fonts/Montserrat-Bold.ttf")))),
    (("OpenSans-Regular", include_bytes!("../fonts/OpenSans-Regular.ttf")), Some(("OpenSans-Bold", include_bytes!("../fonts/OpenSans-Bold.ttf")))),
    (("Oswald-Regular", include_bytes!("../fonts/Oswald-Regular.ttf")), Some(("Oswald-Bold", include_bytes!("../fonts/Oswald-Bold.ttf")))),
    (("Pacifico-Regular", include_bytes!("../fonts/Pacifico-Regular.ttf")), None),
    (("PermanentMarker-Regular", include_bytes!("../fonts/PermanentMarker-Regular.ttf")), None),
    (("PixelifySans-Regular", include_bytes!("../fonts/PixelifySans-Regular.ttf")), Some(("PixelifySans-Bold", include_bytes!("../fonts/PixelifySans-Bold.ttf")))),
    (("Poppins-Regular", include_bytes!("../fonts/Poppins-Regular.ttf")), Some(("Poppins-Bold", include_bytes!("../fonts/Poppins-Bold.ttf")))),
    (("PressStart2P-Regular", include_bytes!("../fonts/PressStart2P-Regular.ttf")), None),
    (("Rajdhani-Regular", include_bytes!("../fonts/Rajdhani-Regular.ttf")), Some(("Rajdhani-Bold", include_bytes!("../fonts/Rajdhani-Bold.ttf")))),
    (("Roboto-Regular", include_bytes!("../fonts/Roboto-Regular.ttf")), Some(("Roboto-Bold", include_bytes!("../fonts/Roboto-Bold.ttf")))),
    (("RobotoCondensed-Regular", include_bytes!("../fonts/RobotoCondensed-Regular.ttf")), Some(("RobotoCondensed-Bold", include_bytes!("../fonts/RobotoCondensed-Bold.ttf")))),
    (("RobotoMono-Regular", include_bytes!("../fonts/RobotoMono-Regular.ttf")), Some(("RobotoMono-Bold", include_bytes!("../fonts/RobotoMono-Bold.ttf")))),
    (("RobotoSlab-Regular", include_bytes!("../fonts/RobotoSlab-Regular.ttf")), Some(("RobotoSlab-Bold", include_bytes!("../fonts/RobotoSlab-Bold.ttf")))),
    (("Saira-Regular", include_bytes!("../fonts/Saira-Regular.ttf")), Some(("Saira-Bold", include_bytes!("../fonts/Saira-Bold.ttf")))),
    (("SairaStencilOne-Regular", include_bytes!("../fonts/SairaStencilOne-Regular.ttf")), None),
    (("ShareTechMono-Regular", include_bytes!("../fonts/ShareTechMono-Regular.ttf")), None),
    (("Silkscreen-Regular", include_bytes!("../fonts/Silkscreen-Regular.ttf")), Some(("Silkscreen-Bold", include_bytes!("../fonts/Silkscreen-Bold.ttf")))),
    (("SpaceMono-Regular", include_bytes!("../fonts/SpaceMono-Regular.ttf")), Some(("SpaceMono-Bold", include_bytes!("../fonts/SpaceMono-Bold.ttf")))),
    (("StardosStencil-Regular", include_bytes!("../fonts/StardosStencil-Regular.ttf")), Some(("StardosStencil-Bold", include_bytes!("../fonts/StardosStencil-Bold.ttf")))),
    (("VT323-Regular", include_bytes!("../fonts/VT323-Regular.ttf")), None),
];

/// Slant of synthesised italics, in degrees (for the faces that carry no italic of their own).
const ITALIC_DEG: f64 = 12.0;
/// Straight pieces per curve segment. Glyph curves are short, so eight keep a 10 mm letter
/// within a few microns of the true curve.
const CURVE_STEPS: usize = 8;

/// The face that draws a font name in a style: what the canvas, the raster and the PDF all use,
/// so one name looks the same in each.
#[derive(Debug, Clone, Copy)]
pub struct Face {
    /// The bundled family, one of [`FAMILIES`].
    pub family: &'static str,
    /// The face's PostScript name, for embedding.
    pub ps_name: &'static str,
    /// The TrueType file.
    pub data: &'static [u8],
    /// Bold was asked for and this family has no bold face: the renderer may embolden.
    pub synth_bold: bool,
    /// Italic was asked for and this family has no italic face: slant the outlines.
    pub synth_italic: bool,
}

/// The bundled family a font name stands for: Times and Georgia-like names map to Liberation
/// Serif, Arial and Helvetica to Liberation Sans, Courier and Consolas-like names to JetBrains
/// Mono, and Inter to Inter. A name that matches none draws in the first family.
fn family_index(family: &str) -> usize {
    let f = family.trim().to_ascii_lowercase();
    if let Some(i) = FAMILIES.iter().position(|b| b.eq_ignore_ascii_case(&f)) {
        return i;
    }
    let has = |w: &[&str]| w.iter().any(|w| f.contains(w));
    if has(&["times", "serif", "georgia", "garamond", "palatino", "cambria"]) && !has(&["sans"]) {
        3
    } else if has(&["arial", "helvetica", "sans"]) {
        2
    } else if has(&["courier", "consolas", "mono", "lucida console"]) {
        1
    } else {
        0
    }
}

/// Resolve a font name and style, preferring embeddable system Arial or Times New Roman
/// when requested and falling back to the bundled faces.
pub fn face(family: &str, bold: bool, italic: bool) -> Face {
    resolve(family, bold, italic, true)
}

/// Whether `family` names exactly Arial (`Some(false)`) or Times New Roman (`Some(true)`), the
/// two families a system font may stand in for. Liberation, Helvetica and the like stay bundled.
fn system_family(family: &str) -> Option<bool> {
    match family.trim().to_ascii_lowercase().as_str() {
        "arial" => Some(false),
        "times new roman" => Some(true),
        _ => None,
    }
}

fn resolve(family: &str, bold: bool, italic: bool, use_system: bool) -> Face {
    let i = family_index(family);
    let (data, name, has_bold, has_italic): (&'static [u8], &'static str, bool, bool) = match i {
        0 => (if bold { INTER_BOLD } else { INTER }, if bold { "Inter-Bold" } else { "Inter-Regular" }, true, false),
        1 => (MONO, "JetBrainsMono-Regular", false, false),
        2 | 3 => {
            let k = usize::from(bold) + 2 * usize::from(italic);
            let set = if i == 2 { &SANS } else { &SERIF };
            let ps: &'static str = match (i, k) {
                (2, 0) => "LiberationSans",
                (2, 1) => "LiberationSans-Bold",
                (2, 2) => "LiberationSans-Italic",
                (2, _) => "LiberationSans-BoldItalic",
                (_, 0) => "LiberationSerif",
                (_, 1) => "LiberationSerif-Bold",
                (_, 2) => "LiberationSerif-Italic",
                _ => "LiberationSerif-BoldItalic",
            };
            let wanted = system_family(family).filter(|serif| *serif == (i == 3));
            match wanted.filter(|_| use_system).and_then(|serif| system(serif, k)) {
                Some((data, ps)) => (data, ps, true, true),
                None => (set[k], ps, true, true),
            }
        }
        _ => {
            let (regular, bolder) = MORE[i - 4];
            let (name, data) = bolder.filter(|_| bold).unwrap_or(regular);
            (data, name, bolder.is_some(), false)
        }
    };
    Face { family: FAMILIES[i], ps_name: name, data, synth_bold: bold && !has_bold, synth_italic: italic && !has_italic }
}

/// Tables required when embedding a standalone TrueType face as a PDF subset.
pub const PDF_SUBSET_TABLES: [&[u8; 4]; 10] = [b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"glyf", b"loca"];

/// Read the same validated table directory for choosing a system font and embedding it.
fn pdf_subset_tables(bytes: &[u8]) -> Option<BTreeMap<[u8; 4], &[u8]>> {
    if !matches!(bytes.get(..4), Some([0, 1, 0, 0] | b"true")) {
        return None;
    }
    let n = usize::from(u16::from_be_bytes(bytes.get(4..6)?.try_into().ok()?));
    let mut tables = BTreeMap::new();
    for record in bytes.get(12..12 + 16 * n)?.chunks_exact(16) {
        let tag = record[..4].try_into().ok()?;
        let off = u32::from_be_bytes(record[8..12].try_into().ok()?) as usize;
        let len = u32::from_be_bytes(record[12..16].try_into().ok()?) as usize;
        if tables.insert(tag, bytes.get(off..off.checked_add(len)?)?).is_some() {
            return None;
        }
    }
    PDF_SUBSET_TABLES.iter().all(|tag| tables.contains_key(*tag)).then_some(tables)
}

/// A TrueType face with the validated tables and glyph locations used for PDF subsetting.
pub struct PdfSubsetSource<'a> {
    pub face: ttf_parser::Face<'a>,
    pub tables: BTreeMap<[u8; 4], &'a [u8]>,
    pub glyph_offsets: Vec<usize>,
}

impl<'a> PdfSubsetSource<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let tables = pdf_subset_tables(bytes)?;
        let face = ttf_parser::Face::parse(bytes, 0).ok()?;
        let count = usize::from(face.number_of_glyphs());
        let loca = tables[b"loca"];
        let offsets = match tables[b"head"].get(50..52)? {
            [0, 0] => loca.get(..2 * (count + 1))?.chunks_exact(2)
                .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])) * 2).collect::<Vec<_>>(),
            [0, 1] => loca.get(..4 * (count + 1))?.chunks_exact(4)
                .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize).collect(),
            _ => return None,
        };
        if offsets.windows(2).any(|pair| pair[0] > pair[1]) || *offsets.last()? > tables[b"glyf"].len() {
            return None;
        }
        Some(Self { face, tables, glyph_offsets: offsets })
    }

    /// Glyph IDs a composite references. Check every record against its glyph and the font.
    pub fn glyph_components(&self, id: usize) -> Option<Vec<usize>> {
        let count = usize::from(self.face.number_of_glyphs());
        let offsets = self.glyph_offsets.get(id..)?.get(..2)?;
        let glyph = self.tables[b"glyf"].get(offsets[0]..offsets[1])?;
        let mut components = Vec::new();
        if glyph.is_empty() {
            return Some(components);
        }
        let mut record = glyph.get(10..)?;
        if i16::from_be_bytes([glyph[0], glyph[1]]) >= 0 {
            return Some(components);
        }
        loop {
            let flags = u16::from_be_bytes(record.get(..2)?.try_into().ok()?);
            let part = usize::from(u16::from_be_bytes(record.get(2..4)?.try_into().ok()?));
            if part >= count {
                return None;
            }
            let args = if flags & 0x01 != 0 { 4 } else { 2 };
            let transform = match flags & 0xc8 {
                0 => 0,
                0x08 => 2,
                0x40 => 4,
                0x80 => 8,
                _ => return None,
            };
            record = record.get(4 + args + transform..)?;
            components.push(part);
            if flags & 0x20 == 0 {
                if flags & 0x100 != 0 {
                    let len = usize::from(u16::from_be_bytes(record.get(..2)?.try_into().ok()?));
                    record.get(2..2 + len)?;
                }
                return Some(components);
            }
        }
    }
}

/// Whether a system font can be subsetted and embedded under its OS/2 embedding flags.
pub fn embeddable(bytes: &[u8]) -> bool {
    let Some(source) = PdfSubsetSource::parse(bytes) else { return false };
    let Some([a, b]) = source.tables[b"OS/2"].get(8..10) else { return false };
    let fs_type = u16::from_be_bytes([*a, *b]);
    fs_type & (0x0002 | 0x0100 | 0x0200) == 0
        && (0..usize::from(source.face.number_of_glyphs())).all(|id| source.glyph_components(id).is_some())
}

/// The first candidate file that [`embeddable`] accepts, so one unusable file does not hide a
/// good one further down the search.
pub fn first_embeddable(candidates: impl IntoIterator<Item = Vec<u8>>) -> Option<Vec<u8>> {
    candidates.into_iter().find(|b| embeddable(b))
}

/// The PostScript names of the system Arial and Times New Roman faces.
const SYSTEM_PS: [[&str; 4]; 2] = [["ArialMT", "Arial-BoldMT", "Arial-ItalicMT", "Arial-BoldItalicMT"], ["TimesNewRomanPSMT", "TimesNewRomanPS-BoldMT", "TimesNewRomanPS-ItalicMT", "TimesNewRomanPS-BoldItalicMT"]];
/// The file names of the system Arial and Times New Roman faces.
const SYSTEM_FILES: [[[&str; 2]; 4]; 2] = [
    [["Arial.ttf", "arial.ttf"], ["Arial Bold.ttf", "arialbd.ttf"], ["Arial Italic.ttf", "ariali.ttf"], ["Arial Bold Italic.ttf", "arialbi.ttf"]],
    [["Times New Roman.ttf", "times.ttf"], ["Times New Roman Bold.ttf", "timesbd.ttf"], ["Times New Roman Italic.ttf", "timesi.ttf"], ["Times New Roman Bold Italic.ttf", "timesbi.ttf"]],
];

/// The system font for `serif` in style `k` from `dirs`, or none when no candidate is embeddable.
fn find_system(dirs: &[&std::path::Path], serif: bool, k: usize) -> Option<(&'static [u8], &'static str)> {
    let fam = usize::from(serif);
    let files = dirs.iter().flat_map(|d| SYSTEM_FILES[fam][k].iter().map(move |f| d.join(f)));
    let bytes = first_embeddable(files.filter_map(|p| std::fs::read(p).ok()))?;
    Some((&*Box::leak(bytes.into_boxed_slice()), SYSTEM_PS[fam][k]))
}

/// The system's own Arial or Times New Roman in a style, when the machine has it: Altium draws
/// with these, and Liberation's capitals are a little shorter, so text placed from their metrics
/// only matches Altium's output pixel for pixel in the real face. Used only for a font named
/// exactly Arial or Times New Roman. The file is read once and kept for the run (never copied
/// into the repo or a release); every readable candidate is checked with [`embeddable`] before
/// the search stops, and `COPPERCRAFT_SYSTEM_FONTS=0` turns the lookup off. The PostScript name
/// differs from Liberation's, so glyph caches and PDF font names keep the two apart.
fn system(serif: bool, k: usize) -> Option<(&'static [u8], &'static str)> {
    static FOUND: std::sync::OnceLock<[[Option<(&'static [u8], &'static str)>; 4]; 2]> = std::sync::OnceLock::new();
    let all = FOUND.get_or_init(|| {
        if std::env::var("COPPERCRAFT_SYSTEM_FONTS").is_ok_and(|v| v == "0") {
            return [[None; 4]; 2];
        }
        let dirs = ["/System/Library/Fonts/Supplemental", "/Library/Fonts", "C:\\Windows\\Fonts", "/usr/share/fonts/truetype/msttcorefonts"].map(std::path::Path::new);
        [false, true].map(|serif| [0, 1, 2, 3].map(|k| find_system(&dirs, serif, k)))
    });
    all[usize::from(serif)][k]
}

/// Whether the family has a bold face of its own. The bold of one without draws regular.
pub fn has_bold(family: &str) -> bool {
    match family_index(family) {
        1 => false,
        i => i < 4 || MORE[i - 4].1.is_some(),
    }
}

/// The TrueType file of the resolved face, for embedding in a PDF.
pub fn font_file(family: &str, bold: bool) -> &'static [u8] {
    face(family, bold, false).data
}

/// One glyph in font units: closed contours, and the advance to the next glyph.
struct Glyph {
    contours: Vec<Vec<(f64, f64)>>,
    advance: f64,
}

/// Font metrics in font units: the cell's ascender and (negative) descender, and the height of
/// the capitals.
#[derive(Clone, Copy)]
struct Metrics {
    ascender: f64,
    descender: f64,
    cap: f64,
}

struct Flatten {
    contours: Vec<Vec<(f64, f64)>>,
    at: (f64, f64),
}

impl Flatten {
    fn push(&mut self, p: (f64, f64)) {
        if let Some(c) = self.contours.last_mut() {
            c.push(p);
        }
        self.at = p;
    }
}

impl ttf_parser::OutlineBuilder for Flatten {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(Vec::new());
        self.push((x as f64, y as f64));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.push((x as f64, y as f64));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (p0, p1, p2) = (self.at, (x1 as f64, y1 as f64), (x as f64, y as f64));
        for i in 1..=CURVE_STEPS {
            let t = i as f64 / CURVE_STEPS as f64;
            let u = 1.0 - t;
            self.push((u * u * p0.0 + 2.0 * u * t * p1.0 + t * t * p2.0, u * u * p0.1 + 2.0 * u * t * p1.1 + t * t * p2.1));
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (p0, p1, p2, p3) = (self.at, (x1 as f64, y1 as f64), (x2 as f64, y2 as f64), (x as f64, y as f64));
        for i in 1..=CURVE_STEPS {
            let t = i as f64 / CURVE_STEPS as f64;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.push((a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0, a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1));
        }
    }
    fn close(&mut self) {}
}

thread_local! {
    static GLYPHS: RefCell<HashMap<(&'static str, char), Rc<Glyph>>> = RefCell::new(HashMap::new());
    static METRICS: RefCell<HashMap<&'static str, Metrics>> = RefCell::new(HashMap::new());
}

/// The one reading of a face's vertical metrics (hhea ascender and descender, OS/2 capital
/// height), in font units, kept per face. The canvas ([`placed`]) and the PDF writer both place
/// text from it.
fn metrics(f: &Face) -> Metrics {
    let read = || {
        let face = ttf_parser::Face::parse(f.data, 0).expect("bundled font parses");
        let ascender = face.ascender() as f64;
        Metrics { ascender, descender: face.descender() as f64, cap: face.capital_height().map_or(ascender * 0.7, f64::from) }
    };
    METRICS.with(|m| *m.borrow_mut().entry(f.ps_name).or_insert_with(read))
}

/// A face's ascender, descender (negative) and capital height as fractions of its em, for
/// setting text by its em size (a PDF font size).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EmMetrics {
    pub ascender: f64,
    pub descender: f64,
    pub cap: f64,
}

pub fn em_metrics(f: &Face) -> EmMetrics {
    let m = metrics(f);
    let upm = f64::from(ttf_parser::Face::parse(f.data, 0).expect("bundled font parses").units_per_em());
    EmMetrics { ascender: m.ascender / upm, descender: m.descender / upm, cap: m.cap / upm }
}

/// How far below its baseline a line of sheet text `height` high reaches in `font`.
pub fn descent(font: &coppercraft_model::pcb::TextFont, height: Coord) -> Coord {
    use coppercraft_model::sch;
    let part = match font {
        coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } => {
            let m = metrics(&face(family, *bold, *italic));
            -m.descender / (m.ascender - m.descender).max(1.0)
        }
        _ => sch::EM * sch::DESCENT,
    };
    (height as f64 * part).round() as Coord
}

/// The other character for the same sign: fonts have the ohm and micro signs, the Greek letters, or both.
fn twin(c: char) -> Option<char> {
    [('\u{2126}', '\u{3a9}'), ('\u{b5}', '\u{3bc}')].into_iter().find_map(|(a, b)| if c == a { Some(b) } else { (c == b).then_some(a) })
}

fn glyph(f: &Face, c: char) -> Rc<Glyph> {
    let key = (f.ps_name, c);
    GLYPHS.with(|g| {
        g.borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                let face = ttf_parser::Face::parse(f.data, 0).expect("bundled font parses");
                let id = face.glyph_index(c).or_else(|| face.glyph_index(twin(c)?)).or_else(|| face.glyph_index('?')).unwrap_or_default();
                let mut f = Flatten { contours: Vec::new(), at: (0.0, 0.0) };
                face.outline_glyph(id, &mut f);
                f.contours.retain(|c| c.len() >= 3);
                Rc::new(Glyph { contours: f.contours, advance: face.glyph_hor_advance(id).unwrap_or(0) as f64 })
            })
            .clone()
    })
}

/// Filled outlines of `text` in `family`, anchored at the lower left corner of the font cell at
/// the origin, before rotation. `height` is the cell height. With `mirror` the text runs to the
/// left and its glyphs flip, as the Stroke font's do. Overlapping contours are merged, so the
/// polygons never overlap one another.
pub fn outlines(text: &str, family: &str, bold: bool, italic: bool, height: Coord, mirror: bool) -> Vec<Polygon> {
    outlines_sized(text, family, bold, italic, height, height, mirror)
}

/// [`outlines`] with each character `width` wide, for text set wider or narrower than it is high.
pub fn outlines_sized(text: &str, family: &str, bold: bool, italic: bool, height: Coord, width: Coord, mirror: bool) -> Vec<Polygon> {
    let f = face(family, bold, italic);
    let m = metrics(&f);
    let cell = (m.ascender - m.descender).max(1.0);
    let (sx, sy) = (width as f64 / cell, height as f64 / cell);
    let shear = if f.synth_italic { ITALIC_DEG.to_radians().tan() } else { 0.0 };
    let mut contours: Vec<Vec<IntPoint<i64>>> = Vec::new();
    let mut x0 = 0.0;
    for c in text.chars() {
        if c == '\n' || c == '\r' {
            continue;
        }
        let g = glyph(&f, c);
        for con in &g.contours {
            let pts: Vec<IntPoint<i64>> = con
                .iter()
                .map(|&(x, y)| {
                    let y = y - m.descender;
                    let x = (x + x0 + y * shear) * sx;
                    IntPoint::new((if mirror { -x } else { x }).round() as i64, (y * sy).round() as i64)
                })
                .collect();
            contours.push(pts);
        }
        x0 += g.advance;
    }
    if contours.is_empty() {
        return Vec::new();
    }
    let mut o: Overlay<i64> = Overlay::new(contours.iter().map(Vec::len).sum());
    for c in &contours {
        o.add_contour(c, ShapeType::Subject);
    }
    crate::shape::polygons(o.overlay(OverlayRule::Subject, FillRule::NonZero))
}

/// The box of the filled outlines of `text`, in the frame of [`outlines_sized`].
pub fn bounds_sized(text: &str, family: &str, bold: bool, italic: bool, height: Coord, width: Coord, mirror: bool) -> Option<Rect> {
    let f = face(family, bold, italic);
    let m = metrics(&f);
    let cell = (m.ascender - m.descender).max(1.0);
    let (sx, sy) = (width as f64 / cell, height as f64 / cell);
    let shear = if f.synth_italic { ITALIC_DEG.to_radians().tan() } else { 0.0 };
    let (mut lo, mut hi) = (pt(Coord::MAX, Coord::MAX), pt(Coord::MIN, Coord::MIN));
    let mut any = false;
    let mut x0 = 0.0;
    for c in text.chars() {
        if c == '\n' || c == '\r' {
            continue;
        }
        let g = glyph(&f, c);
        for &(x, y) in g.contours.iter().flatten() {
            let y = y - m.descender;
            let x = (x + x0 + y * shear) * sx;
            let q = pt((if mirror { -x } else { x }).round() as Coord, (y * sy).round() as Coord);
            lo = pt(lo.x.min(q.x), lo.y.min(q.y));
            hi = pt(hi.x.max(q.x), hi.y.max(q.y));
            any = true;
        }
        x0 += g.advance;
    }
    any.then(|| Rect::new(lo, hi))
}

/// Where the ink of `text` starts on its baseline, in the frame of [`outlines_sized`]: the left
/// edge of its first letter (the right edge when mirrored), at the height of the baseline.
pub fn ink_start(text: &str, family: &str, bold: bool, italic: bool, height: Coord, width: Coord, mirror: bool) -> Point {
    let f = face(family, bold, italic);
    let m = metrics(&f);
    let cell = (m.ascender - m.descender).max(1.0);
    let shear = if f.synth_italic { ITALIC_DEG.to_radians().tan() } else { 0.0 };
    let mut pen = 0.0;
    let mut left = None;
    for c in text.chars() {
        if c == '\n' || c == '\r' {
            continue;
        }
        let g = glyph(&f, c);
        if let Some(lo) = g.contours.iter().flatten().map(|&(x, y)| pen + x + (y - m.descender) * shear).reduce(f64::min) {
            left = Some(lo);
            break;
        }
        pen += g.advance;
    }
    let x = (left.unwrap_or(0.0) * width as f64 / cell).round() as Coord;
    pt(if mirror { -x } else { x }, (-m.descender * height as f64 / cell).round() as Coord)
}

/// The pen advance of `text` (its width before any slant), in nanometres.
pub fn advance(text: &str, family: &str, bold: bool, height: Coord) -> Coord {
    advance_styled(text, family, bold, false, height)
}

/// [`advance`] in a style: a real italic face can be narrower or wider than its upright.
pub fn advance_styled(text: &str, family: &str, bold: bool, italic: bool, height: Coord) -> Coord {
    advance_sized(text, family, bold, italic, height)
}

/// [`advance_styled`] with each character `width` wide.
pub fn advance_sized(text: &str, family: &str, bold: bool, italic: bool, width: Coord) -> Coord {
    let f = face(family, bold, italic);
    let m = metrics(&f);
    let s = width as f64 / (m.ascender - m.descender).max(1.0);
    (text.chars().filter(|c| *c != '\n' && *c != '\r').map(|c| glyph(&f, c).advance).sum::<f64>() * s).round() as Coord
}

/// The lines schematic text frame `f` shows in `width`: wrapped by the widths of its TrueType
/// font, or by an average letter for the schematic default.
pub fn frame_lines(f: &coppercraft_model::sch::TextFrame, width: Coord) -> Vec<String> {
    if f.is_collapsed() {
        return vec![];
    }
    if f.style.no_wrap {
        let lines = f.text.lines().map(str::to_string);
        if !f.style.clip {
            return lines.collect();
        }
        // Clip To Area: each line keeps the letters that fit before the right edge.
        let measure = |s: &str| match &f.font {
            coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } => advance_styled(s, family, *bold, *italic, f.size),
            coppercraft_model::pcb::TextFont::Stroke | coppercraft_model::pcb::TextFont::StrokeAltium => (s.chars().count() as f64 * f.size as f64 * 0.6) as Coord,
        };
        return lines.map(|l| {
            let fits = l.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|&end| measure(&l[..end]) <= width).last().unwrap_or(0);
            l[..fits].to_string()
        }).collect();
    }
    match &f.font {
        coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } => coppercraft_model::sch::wrap_by(&f.text, width, |s| advance_styled(s, family, *bold, *italic, f.size)),
        coppercraft_model::pcb::TextFont::Stroke | coppercraft_model::pcb::TextFont::StrokeAltium => coppercraft_model::sch::wrap_text(&f.text, f.size, width),
    }
}

/// How [`placed`] sets a text: the turn, and for each line its letters and where the lower left
/// corner of its cell goes before the turn.
struct Setting<'a> {
    sin: f64,
    cos: f64,
    lines: Vec<(&'a str, f64, f64)>,
}

impl Setting<'_> {
    fn turn(&self, x: f64, y: f64) -> Point {
        pt((x * self.cos - y * self.sin).round() as Coord, (x * self.sin + y * self.cos).round() as Coord)
    }
}

fn setting<'a>(text: &'a str, family: &str, bold: bool, italic: bool, height: Coord, angle: f64, anchor: (f64, f64)) -> Setting<'a> {
    let a = angle.rem_euclid(360.0);
    let (angle, anchor) = if a > 90.0 && a <= 270.0 { (angle - 180.0, (1.0 - anchor.0, 1.0 - anchor.1)) } else { (angle, anchor) };
    let m = metrics(&face(family, bold, italic));
    let s = height as f64 / (m.ascender - m.descender).max(1.0);
    let (base, cap) = (-m.descender * s, m.cap * s);
    let (sin, cos) = angle.to_radians().sin_cos();
    let line = |(k, line): (usize, &'a str)| {
        let w = advance_styled(line, family, bold, italic, height) as f64;
        (line, -anchor.0 * w, -(base + anchor.1 * cap) - k as f64 * height as f64)
    };
    Setting { sin, cos, lines: text.lines().enumerate().map(line).collect() }
}

/// The bars over a schematic name set in `font` with [`placed`]'s anchor (see
/// [`coppercraft_model::sch_look::overbars`]). The schematic default measures as Arial.
pub fn overbars(font: &coppercraft_model::pcb::TextFont, l: &coppercraft_model::sch::LabelPlace, bars: &[(f64, f64)]) -> Vec<[Point; 2]> {
    use coppercraft_model::{sch, sch_look};
    let h = l.size as f64;
    if let coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } = font {
        let m = metrics(&face(family, *bold, *italic));
        let cap = m.cap * h / (m.ascender - m.descender).max(1.0);
        return sch_look::overbars(l, bars, (1.0 - l.anchor.1) * cap, |s| advance_styled(s, family, *bold, *italic, l.size) as f64);
    }
    sch_look::overbars(l, bars, (1.0 - l.anchor.1) * sch::CAP * sch::EM * h, |s| sch::text_ems(s) * sch::EM * h)
}

/// The underline of text frame line `line` drawn at `at`, with `ax` of its width left of it.
pub fn underline(f: &coppercraft_model::sch::TextFrame, line: &str, at: Point, ax: f64) -> [Point; 2] {
    let place = coppercraft_model::sch::LabelPlace { text: line.into(), at, anchor: (ax, 1.0), size: f.size, angle: 0.0, flipped: false };
    let r = coppercraft_model::sch::label_rect(&place);
    let (x, width) = match &f.font {
        coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } => {
            let width = advance_styled(line, family, *bold, *italic, f.size);
            (at.x - (ax * width as f64) as Coord, width)
        }
        coppercraft_model::pcb::TextFont::Stroke | coppercraft_model::pcb::TextFont::StrokeAltium => (r.min.x, r.width()),
    };
    let y = r.min.y - f.size / 10;
    [pt(x, y), pt(x + width, y)]
}

/// Outlines of `text` set as schematic text is: `height` the cell, `anchor` the fraction of the
/// advance width and of the capital height that sits on `at` ((0, 0) the left end of the
/// baseline, (0.5, 0.5) the middle of the capitals), turned `angle` degrees counter-clockwise,
/// and turned half round when it would read upside down (as Altium keeps it). Further lines
/// stack one cell below the first.
#[allow(clippy::too_many_arguments)]
pub fn placed(text: &str, family: &str, bold: bool, italic: bool, height: Coord, at: Point, angle: f64, anchor: (f64, f64)) -> Vec<Polygon> {
    let set = setting(text, family, bold, italic, height, angle, anchor);
    let mut out = Vec::new();
    for &(line, dx, dy) in &set.lines {
        let at = |p: &Point| at + set.turn(p.x as f64 + dx, p.y as f64 + dy);
        out.extend(outlines(line, family, bold, italic, height, false).iter().map(|p| Polygon { outline: p.outline.iter().map(at).collect(), holes: p.holes.iter().map(|h| h.iter().map(at).collect()).collect() }));
    }
    out
}

/// The cell height of a [`letter`].
pub const LETTER_CELL: Coord = 10_000_000;

/// One letter's outline, as [`outlines`] gives it at [`LETTER_CELL`]: what [`placed_letters`]
/// moves into place.
pub fn letter(c: char, family: &str, bold: bool, italic: bool) -> Vec<Polygon> {
    outlines(c.encode_utf8(&mut [0; 4]), family, bold, italic, LETTER_CELL, false)
}

/// [`placed`] at the origin, one letter at a time, for a canvas that keeps each letter's
/// triangles: `each` gets a letter and the map from a point of its [`letter`] to its place in the
/// text. Letters are not merged with their neighbours, so setting a text is only arithmetic.
#[allow(clippy::too_many_arguments)]
pub fn placed_letters(text: &str, family: &str, bold: bool, italic: bool, height: Coord, angle: f64, anchor: (f64, f64), mut each: impl FnMut(char, &dyn Fn(Point) -> Point)) {
    let set = setting(text, family, bold, italic, height, angle, anchor);
    let f = face(family, bold, italic);
    let m = metrics(&f);
    let s = height as f64 / (m.ascender - m.descender).max(1.0);
    let k = height as f64 / LETTER_CELL as f64;
    for &(line, dx, dy) in &set.lines {
        let mut x0 = 0.0;
        for c in line.chars().filter(|c| *c != '\r') {
            each(c, &|p| set.turn(p.x as f64 * k + x0 * s + dx, p.y as f64 * k + dy));
            x0 += glyph(&f, c).advance;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_system_arial_or_times_stands_in_for_liberation_with_the_same_widths() {
        let mut used_system = false;
        for (name, liberation) in [("Arial", "LiberationSans"), ("Times New Roman", "LiberationSerif")] {
            for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
                let f = face(name, bold, italic);
                let parsed = ttf_parser::Face::parse(f.data, 0).expect("the chosen face parses");
                let k = usize::from(bold) + 2 * usize::from(italic);
                let want_system = if name == "Arial" { SYSTEM_PS[0][k] } else { SYSTEM_PS[1][k] };
                assert!(f.ps_name == want_system || f.ps_name.starts_with(liberation), "{name} {bold} {italic}: {}", f.ps_name);
                // Whichever face is used, a different PostScript name tells the two apart in caches
                // and PDFs, and Arial and Liberation Sans (Times and Liberation Serif) advance alike.
                if !f.ps_name.starts_with(liberation) {
                    used_system = true;
                    let lib = ttf_parser::Face::parse(face_liberation(name, bold, italic), 0).unwrap();
                    let adv = |p: &ttf_parser::Face, c: char| p.glyph_index(c).and_then(|g| p.glyph_hor_advance(g)).map(|a| f64::from(a) / f64::from(p.units_per_em()));
                    for c in "Hxg0.".chars() {
                        let (a, b) = (adv(&parsed, c).unwrap(), adv(&lib, c).unwrap());
                        assert!((a - b).abs() < 0.002, "{name} {c}: {a} vs {b}");
                    }
                }
            }
        }
        if !used_system {
            println!("skipping comparison with system Arial and Times New Roman: they are not installed");
        }
    }

    #[test]
    fn system_font_files_are_picked_for_the_right_family_and_style() {
        let dir = std::env::temp_dir().join(format!("coppercraft-system-fonts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let names = [
            ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"],
            ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"],
        ];
        for (fam, set) in [&SANS, &SERIF].into_iter().enumerate() {
            for (k, name) in names[fam].iter().enumerate() {
                std::fs::write(dir.join(name), set[k]).unwrap();
            }
        }
        let dirs = [dir.as_path()];
        for (fam, set) in [&SANS, &SERIF].into_iter().enumerate() {
            for (k, bytes) in set.iter().enumerate() {
                let (data, ps) = find_system(&dirs, fam == 1, k).expect("the test font file is found");
                assert_eq!(ps, SYSTEM_PS[fam][k]);
                assert!(data == *bytes, "{}", SYSTEM_PS[fam][k]);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A copy of Liberation Sans with its OS/2 `fsType` set to `fs`.
    fn with_fs_type(fs: u16) -> Vec<u8> {
        let mut b = SANS[0].to_vec();
        let n = usize::from(u16::from_be_bytes([b[4], b[5]]));
        let r = (0..n).map(|i| 12 + 16 * i).find(|&r| &b[r..r + 4] == b"OS/2").expect("an OS/2 table");
        let off = u32::from_be_bytes([b[r + 8], b[r + 9], b[r + 10], b[r + 11]]) as usize;
        b[off + 8..off + 10].copy_from_slice(&fs.to_be_bytes());
        b
    }

    #[test]
    fn only_faces_the_pdf_subsetter_can_embed_are_chosen_and_the_search_goes_on_past_bad_ones() {
        assert!(embeddable(&with_fs_type(0)) && embeddable(&with_fs_type(0x0004)) && embeddable(SERIF[0]));
        for (why, fs) in [("restricted", 0x0002), ("no subsetting", 0x0100), ("bitmap only", 0x0200)] {
            assert!(!embeddable(&with_fs_type(fs)), "{why}");
        }
        assert!(!embeddable(b"not a font") && !embeddable(&SANS[0][..200]));
        let mut otto = SANS[0].to_vec();
        otto[..4].copy_from_slice(b"OTTO");
        assert!(!embeddable(&otto), "CFF outlines have no glyf table to subset");
        let good = with_fs_type(0);
        let picked = first_embeddable([b"junk".to_vec(), with_fs_type(0x0100), with_fs_type(0x0200), good.clone(), SERIF[0].to_vec()]);
        assert_eq!(picked, Some(good));
        assert_eq!(first_embeddable([with_fs_type(0x0002)]), None);
    }

    #[test]
    fn only_arial_and_times_new_roman_may_use_a_system_font() {
        assert_eq!(system_family(" Arial "), Some(false));
        assert_eq!(system_family("times new roman"), Some(true));
        for other in ["Liberation Sans", "Liberation Serif", "Helvetica", "Times", "Inter", "Courier New"] {
            assert_eq!(system_family(other), None, "{other}");
            // Explicit Liberation stays bundled whatever the host has installed.
            assert_eq!(face(other, false, false).ps_name, resolve(other, false, false, false).ps_name);
        }
        assert_eq!(face("Liberation Sans", true, false).ps_name, "LiberationSans-Bold");
        assert_eq!(face("Liberation Serif", false, true).ps_name, "LiberationSerif-Italic");
    }

    fn face_liberation(name: &str, bold: bool, italic: bool) -> &'static [u8] {
        let k = usize::from(bold) + 2 * usize::from(italic);
        if name == "Arial" { SANS[k] } else { SERIF[k] }
    }

    use super::*;

    #[test]
    fn font_names_resolve_to_bundled_faces_with_real_styles() {
        let name = |f: &str, b, i| resolve(f, b, i, false).ps_name;
        assert_eq!(name("Times New Roman", false, false), "LiberationSerif");
        assert_eq!(name("Times New Roman", true, true), "LiberationSerif-BoldItalic");
        assert_eq!(name("Arial", true, false), "LiberationSans-Bold");
        assert_eq!(name("Helvetica", false, true), "LiberationSans-Italic");
        assert_eq!(name("Courier New", false, false), "JetBrainsMono-Regular");
        assert_eq!(name("Inter", true, false), "Inter-Bold");
        assert_eq!(name("Wingdings", false, false), "Inter-Regular");
        // Real faces are not synthesised; missing ones are.
        let f = resolve("Times New Roman", true, true, false);
        assert!(!f.synth_bold && !f.synth_italic);
        let m = face("Courier New", true, true);
        assert!(m.synth_bold && m.synth_italic);
        assert!(face("Inter", false, true).synth_italic);
        // Every face parses, and Times is a different (narrower) face than Arial.
        for fam in FAMILIES {
            for (b, i) in [(false, false), (true, false), (false, true), (true, true)] {
                assert!(ttf_parser::Face::parse(face(fam, b, i).data, 0).is_ok(), "{fam} {b} {i}");
            }
        }
        assert!(advance("The quick brown fox", "Times New Roman", false, 1_000_000) < advance("The quick brown fox", "Arial", false, 1_000_000));
    }

    #[test]
    fn every_listed_family_draws_in_its_own_file() {
        for (i, fam) in FAMILIES.into_iter().enumerate() {
            let has_italic = matches!(i, 2 | 3);
            for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
                let f = resolve(fam, bold, italic, false);
                let face = ttf_parser::Face::parse(f.data, 0).unwrap();
                let named = |id| face.names().into_iter().filter(|n| n.name_id == id).filter_map(|n| n.to_string()).collect::<Vec<_>>();
                assert!(named(1).iter().chain(&named(16)).any(|n| n == fam), "{fam}: {:?}", named(1));
                assert!(i < 4 || named(6).iter().any(|n| n == f.ps_name), "{}: {:?}", f.ps_name, named(6));
                assert_eq!((f.synth_bold, f.synth_italic), (bold && !has_bold(fam), italic && !has_italic), "{fam} {bold} {italic}");
                assert!(!outlines("R1 +5V", fam, bold, italic, 1_000_000, false).is_empty(), "{fam} {bold} {italic}");
                assert!(embeddable(f.data), "{fam} goes into a PDF");
            }
        }
        assert_eq!(resolve("Roboto Condensed", true, false, false).ps_name, "RobotoCondensed-Bold");
        // An ohm sign in a font with only the Greek letter, and the other way round.
        assert_eq!((twin('\u{2126}'), twin('\u{3bc}'), twin('A')), (Some('\u{3a9}'), Some('\u{b5}'), None));
    }

    #[test]
    fn truetype_frames_wrap_by_their_letters() {
        let f = |family: &str| coppercraft_model::sch::TextFrame {
            text: "iiii iiii iiii WWWW WWWW WWWW".into(),
            size: 1_000_000,
            font: coppercraft_model::pcb::TextFont::TrueType { family: family.into(), bold: false, italic: false },
            a: Point::ZERO,
            b: Point::ZERO,
            style: Default::default(),
            border: true,
            fill: false,
            note: false,
            author: String::new(),
            color: None,
        };
        let width = 6_000_000;
        for family in FAMILIES {
            let lines = frame_lines(&f(family), width);
            assert!(lines.iter().all(|l| advance(l, family, false, 1_000_000) <= width), "{family}: {lines:?}");
        }
        // Narrow i's share a line in a proportional font.
        assert!(frame_lines(&f("Inter"), width)[0].contains("iiii iiii"));
    }

    #[test]
    fn counters_are_holes_and_dots_are_their_own_polygons() {
        let o = outlines("O", "Inter", false, false, 1_000_000, false);
        assert_eq!((o.len(), o[0].holes.len()), (1, 1));
        assert_eq!(outlines("i", "Inter", false, false, 1_000_000, false).len(), 2);
        assert!(outlines(" ", "Inter", false, false, 1_000_000, false).is_empty());
    }

    #[test]
    fn scales_to_the_cell_and_mirrors_to_the_left() {
        let r: coppercraft_geom::Rect = outlines("Hg", "JetBrains Mono", false, false, 2_000_000, false).iter().flat_map(|p| p.outline.clone()).collect();
        assert!(r.min.y >= 0 && r.max.y <= 2_000_000 && r.min.x >= 0, "{r:?}");
        let m: coppercraft_geom::Rect = outlines("Hg", "JetBrains Mono", false, false, 2_000_000, true).iter().flat_map(|p| p.outline.clone()).collect();
        assert!(m.max.x <= 0 && (m.min.x + r.max.x).abs() < 10, "{m:?} {r:?}");
        // Mono advances are all equal; italics lean right; unknown families draw in Inter.
        assert_eq!(advance("ii", "JetBrains Mono", false, 1_000_000), advance("MM", "JetBrains Mono", false, 1_000_000));
        let it: coppercraft_geom::Rect = outlines("I", "Inter", false, true, 1_000_000, false).iter().flat_map(|p| p.outline.clone()).collect();
        let up: coppercraft_geom::Rect = outlines("I", "Inter", false, false, 1_000_000, false).iter().flat_map(|p| p.outline.clone()).collect();
        assert!(it.max.x > up.max.x);
        assert_eq!(outlines("A", "Nope", true, false, 1_000_000, false), outlines("A", "inter", true, false, 1_000_000, false));
    }

    #[test]
    fn placed_text_sits_on_its_anchor_and_reads_upright() {
        let bbox = |p: &[Polygon]| p.iter().flat_map(|p| p.outline.clone()).collect::<coppercraft_geom::Rect>();
        let at = pt(10_000_000, 5_000_000);
        // Left end of the baseline: capitals rise from `at` to the cap height and no further.
        let h = bbox(&placed("H", "Liberation Sans", false, false, 2_540_000, at, 0.0, (0.0, 0.0)));
        let top = bbox(&placed("H", "Liberation Sans", false, false, 2_540_000, at, 0.0, (0.0, 1.0)));
        assert!((h.min.y - at.y).abs() < 5_000 && (top.max.y - at.y).abs() < 50_000 && h.height() > 1_400_000, "{h:?} {top:?}");
        // Centred, and turned half round it stays where it was (it reads the same way up).
        let c = bbox(&placed("H", "Liberation Sans", false, false, 2_540_000, at, 0.0, (0.5, 0.5)));
        let u = bbox(&placed("H", "Liberation Sans", false, false, 2_540_000, at, 180.0, (0.5, 0.5)));
        assert!(((c.min.x + c.max.x) / 2 - at.x).abs() < 120_000 && (c.min.x - u.min.x).abs() < 5 && (c.max.y - u.max.y).abs() < 5, "{c:?} {u:?}");
        // A quarter turn stands the text up, reading bottom to top.
        let v = bbox(&placed("HHH", "Liberation Sans", false, false, 2_540_000, at, 90.0, (0.0, 0.0)));
        assert!(v.height() > v.width() && v.min.y >= at.y - 5_000 && v.max.x <= at.x + 5_000, "{v:?}");
        // Arial's metrics: a 10 point line of capitals is as wide in Liberation Sans as in Arial.
        assert!((advance("HELLO", "Liberation Sans", false, 1_117_000) - 3_279_000).abs() < 30_000, "{}", advance("HELLO", "Liberation Sans", false, 1_117_000));
    }

    /// The canvas sets a text from letters it has already triangulated: they land where the
    /// merged outline of the whole text does.
    #[test]
    fn letters_set_one_at_a_time_land_where_the_whole_text_does() {
        for (family, bold, italic) in [("Liberation Sans", true, false), ("JetBrains Mono", false, true), ("Times New Roman", false, true)] {
            for (angle, anchor) in [(0.0, (0.0, 0.0)), (37.5, (0.5, 0.5)), (90.0, (1.0, 1.0)), (200.0, (0.0, 1.0))] {
                let (text, height) = ("Rg 4k7\nVCC_3V3", 1_270_001);
                let whole: coppercraft_geom::Rect = placed(text, family, bold, italic, height, pt(0, 0), angle, anchor).iter().flat_map(|p| p.outline.clone()).collect();
                let (mut pts, mut letters) = (vec![], 0);
                placed_letters(text, family, bold, italic, height, angle, anchor, |c, to| {
                    letters += 1;
                    pts.extend(letter(c, family, bold, italic).iter().flat_map(|p| p.outline.iter().map(|&q| to(q)).collect::<Vec<_>>()));
                });
                let set: coppercraft_geom::Rect = pts.into_iter().collect();
                let near = |a: Point, b: Point| (a.x - b.x).abs() <= 2 && (a.y - b.y).abs() <= 2;
                assert!(letters == 13 && near(whole.min, set.min) && near(whole.max, set.max), "{family} at {angle}: {whole:?} {set:?}");
            }
        }
    }

    /// The canvas keeps one outline per string at the origin and moves it to each copy.
    #[test]
    fn placed_text_is_the_same_outline_moved_to_its_point() {
        let at = pt(12_345_677, -7_654_321);
        for (angle, anchor) in [(0.0, (0.0, 0.0)), (37.5, (0.5, 0.5)), (90.0, (1.0, 1.0)), (200.0, (0.0, 1.0))] {
            let moved: Vec<Polygon> = placed("Rg 4k7", "Liberation Sans", true, false, 1_270_001, pt(0, 0), angle, anchor)
                .iter()
                .map(|p| Polygon { outline: p.outline.iter().map(|&q| q + at).collect(), holes: p.holes.iter().map(|h| h.iter().map(|&q| q + at).collect()).collect() })
                .collect();
            assert_eq!(moved, placed("Rg 4k7", "Liberation Sans", true, false, 1_270_001, at, angle, anchor), "angle {angle}");
        }
    }
}
