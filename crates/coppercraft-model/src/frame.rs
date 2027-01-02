//! Sheet frames: the border, zone markers and title block around a schematic sheet, drawn from a
//! sheet template (`.ccsheet`, like Altium's `.SchDot`). One template fits every paper size: the
//! border and zones follow the sheet, and the title block sits in its bottom right corner.
//!
//! A template is line-oriented canonical JSON like the other formats: a header line with the
//! frame's measures, then one line per title block object (`line`, `rect`, `text`, `logo`),
//! sorted by id. Object coordinates are nanometres from the bottom right corner of the drawing
//! border, so they are zero or negative in x and zero or positive in y.
//! The optional header `block_bounds` says where the title block is, in place of the lines and
//! rectangles; it draws nothing.
//! With the optional header `column` the title block is instead a band down the whole right edge of
//! the paper, filled by `row` objects that stack and wrap ([`Column`], [`Row`]).
//!
//! Text may hold fields in braces, filled in when the frame is drawn ([`Fields`]):
//! `{Title}`, `{DocumentNumber}`, `{Revision}`, `{DrawnBy}`, `{CheckedBy}`, `{Company}`, `{Date}`,
//! `{SheetNumber}`, `{SheetTotal}`, `{DocumentName}` (the sheet's file), `{ProjectName}` and
//! `{Size}` (the paper), or any other parameter name, such as the revision history rows
//! `{Rev1}`, `{Rev1Date}`, `{Rev1Note}` and `{Rev1By}` the CopperCraft and Column templates show, or
//! the drawing notes `{Note1}`, `{Note2}`... `{CurrentRevision}` is the revision set by hand, else the
//! newest of those rows, else the one from version control. A sheet parameter wins over a project parameter of the same name,
//! which wins over the automatic value (the revision from version control, the date of the last
//! save or commit, the sheet's own name for the title).
//!
//! [`draw`] turns a sheet into plain [`Prim`]s, which the app, the PNG renderer and the PDF writer
//! all paint the same way.

use crate::file::{Doc, Error, format_err, parse_doc};
use crate::geom::{Coord, Point, Rect, mm, pt};
use crate::sch::{Justify, Sheet, justify_anchor};
use crate::{Id, Project};
use serde::{Deserialize, Serialize};

mod board;
mod column;
mod fields;
pub mod inter;
pub use board::{BOARD_VALUES, names as text_values};
pub use fields::{Fields, Stamp, child_sheet, date_of, in_list, key, paper_for, sheet_called, sheet_order, sheet_tree, sheets_in_doubt};
pub use column::{Cell, Column, Each, Row};

pub const FORMAT: &str = "ccsheet 1";
pub const EXT: &str = "ccsheet";
/// The template a sheet that names none uses: sheets saved without one keep their look.
pub const DEFAULT: &str = "Standard";
/// The template a new sheet is given.
pub const NEW: &str = "Column";
/// Templates every project has; a project's own `templates/*.ccsheet` of the same name win.
pub const BUILT_IN: [&str; 7] = [
    include_str!("../../../templates/sheets/Column.ccsheet"),
    include_str!("../../../templates/sheets/CopperCraft.ccsheet"),
    include_str!("../../../templates/sheets/Standard.ccsheet"), include_str!("../../../templates/sheets/Compact.ccsheet"), include_str!("../../../templates/sheets/Border.ccsheet"), include_str!("../../../templates/sheets/AltiumBorder.ccsheet"), include_str!("../../../templates/sheets/None.ccsheet"),
];

// ---- paper sizes

/// A standard paper size: its name, what people also call it, and its landscape width and height.
pub struct Paper {
    pub name: &'static str,
    pub label: &'static str,
    pub width: Coord,
    pub height: Coord,
}

const fn paper(name: &'static str, label: &'static str, w_um: i64, h_um: i64) -> Paper {
    Paper { name, label, width: w_um * 1000, height: h_um * 1000 }
}

/// ISO A4 to A0, then ANSI A to E.
pub const PAPERS: [Paper; 10] = [
    paper("A4", "A4 (297 x 210 mm)", 297_000, 210_000),
    paper("A3", "A3 (420 x 297 mm)", 420_000, 297_000),
    paper("A2", "A2 (594 x 420 mm)", 594_000, 420_000),
    paper("A1", "A1 (841 x 594 mm)", 841_000, 594_000),
    paper("A0", "A0 (1189 x 841 mm)", 1_189_000, 841_000),
    paper("A", "ANSI A, Letter (11 x 8.5 in)", 279_400, 215_900),
    paper("B", "ANSI B, Tabloid (17 x 11 in)", 431_800, 279_400),
    paper("C", "ANSI C (22 x 17 in)", 558_800, 431_800),
    paper("D", "ANSI D (34 x 22 in)", 863_600, 558_800),
    paper("E", "ANSI E (44 x 34 in)", 1_117_600, 863_600),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    #[default]
    Landscape,
    Portrait,
}

impl Orientation {
    pub fn of(size: Point) -> Orientation {
        if size.y > size.x { Orientation::Portrait } else { Orientation::Landscape }
    }
    pub fn parse(s: &str) -> Option<Orientation> {
        match s.trim().to_ascii_lowercase().as_str() {
            "landscape" | "l" => Some(Orientation::Landscape),
            "portrait" | "p" => Some(Orientation::Portrait),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Orientation::Landscape => "Landscape",
            Orientation::Portrait => "Portrait",
        }
    }
}

/// The paper called `name` (A4, a3, "ANSI B", Letter, Tabloid), landscape.
pub fn paper_named(name: &str) -> Option<&'static Paper> {
    let n = name.trim().to_ascii_uppercase().replace(' ', "");
    let n = match n.as_str() {
        "LETTER" | "ANSIA" => "A",
        "TABLOID" | "LEDGER" | "ANSIB" => "B",
        "ANSIC" => "C",
        "ANSID" => "D",
        "ANSIE" => "E",
        other => other,
    };
    PAPERS.iter().find(|p| p.name == n)
}

/// The size of paper `p` turned to `o`.
pub fn paper_size(p: &Paper, o: Orientation) -> Point {
    match o {
        Orientation::Landscape => pt(p.width, p.height),
        Orientation::Portrait => pt(p.height, p.width),
    }
}

/// The standard paper a sheet of `size` is (within half a millimetre), either way round.
pub fn paper_of(size: Point) -> Option<&'static Paper> {
    let close = |a: Coord, b: Coord| (a - b).abs() <= 500_000;
    let (w, h) = (size.x.max(size.y), size.x.min(size.y));
    PAPERS.iter().find(|p| close(p.width, w) && close(p.height, h))
}

// ---- templates

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Template {
    /// Use the bundled CopperCraft mark when no project logo is set.
    #[serde(default)]
    pub coppercraft_logo: bool,
    /// Space reserved for the title block, relative to the drawing border's bottom right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_bounds: Option<Rect>,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// From the paper's edge to the outer frame line.
    pub margin: Coord,
    /// The zone strip between the outer frame line and the drawing border; 0 for no zones.
    pub strip: Coord,
    /// About how long a zone is; the counts across and down round to it.
    pub zone: Coord,
    /// The frame lines and the title block's outline.
    pub frame_width: Coord,
    /// Every other line.
    pub line_width: Coord,
    /// The outer frame line on the paper side of the zone strip; 0 draws it as `frame_width`.
    pub outer_width: Coord,
    /// How far zone dividers reach into the strip from the outer line; 0 for all the way across.
    pub zone_ticks: Coord,
    /// Altium's look: black serif zone labels and frame, and its zone counts for the paper.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub altium: bool,
    /// The title block is a band down the paper's right edge, filled by [`Object::Row`]s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<Column>,
    pub objects: Vec<Object>,
}

#[derive(Serialize, Deserialize)]
struct Header {
    format: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    coppercraft_logo: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    block_bounds: Option<Rect>,
    name: String,
    #[serde(default)]
    description: String,
    margin: Coord,
    strip: Coord,
    zone: Coord,
    frame_width: Coord,
    line_width: Coord,
    #[serde(default, skip_serializing_if = "is_zero")]
    outer_width: Coord,
    #[serde(default, skip_serializing_if = "is_zero")]
    zone_ticks: Coord,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    altium: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    column: Option<Column>,
}

/// How a template text is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// A small grey capitalised caption naming a cell.
    Label,
    /// A caption in the value's ink, as written (Altium's "Title", "Size", "Drawn By:").
    Caption,
    /// A filled-in value.
    #[default]
    Value,
    /// A value that stands out (the title).
    Strong,
}

/// One object of a title block. Coordinates are from the drawing border's bottom right corner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Object {
    Line { id: Id, a: Point, b: Point },
    /// A box; `shade` fills it with a light tint.
    Rect {
        id: Id,
        min: Point,
        max: Point,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        shade: bool,
    },
    /// Text, with fields in braces. `fit` is the widest it may be: longer text shrinks to fit.
    Text {
        id: Id,
        at: Point,
        text: String,
        size: Coord,
        #[serde(default)]
        justify: Justify,
        #[serde(default)]
        style: Style,
        #[serde(default, skip_serializing_if = "is_zero")]
        fit: Coord,
    },
    /// Where the project's logo goes, scaled to fit and centred; the company name when there is
    /// no logo.
    Logo { id: Id, min: Point, max: Point },
    /// A row of a column title block; only drawn when the template has a `column`.
    Row(Row),
}

fn is_zero(c: &Coord) -> bool {
    *c == 0
}

impl Object {
    pub fn id(&self) -> Id {
        match self {
            Object::Line { id, .. } | Object::Rect { id, .. } | Object::Text { id, .. } | Object::Logo { id, .. } => *id,
            Object::Row(r) => r.id,
        }
    }
}

impl Template {
    /// Resolve the logo without adding bundled assets to project data.
    pub fn logo<'a>(&self, project_logo: &'a [u8]) -> &'a [u8] {
        logo_png(project_logo, self.art())
    }

    fn art(&self) -> Art {
        if self.coppercraft_logo { Art::ProjectOrLine } else { Art::Project }
    }

    /// Whether the title block shows a CopperCraft mark in the logo's place until the project has one.
    pub fn has_logo(&self) -> bool {
        self.coppercraft_logo || self.objects.iter().any(|o| matches!(o, Object::Row(r) if r.cells.iter().any(|c| c.logo == Some(Art::ProjectOrMark))))
    }

    /// Whether the title block has a place for the drawing notes (`{Note1}`...).
    pub fn shows_notes(&self) -> bool {
        let names_one = |text: &str| text.split('{').skip(1).any(|f| f.split_once('}').is_some_and(|(name, _)| in_list(name, "note")));
        self.objects.iter().any(|o| match o {
            Object::Row(r) => r.list.eq_ignore_ascii_case("note") || r.cells.iter().any(|c| names_one(&c.text)),
            Object::Text { text, .. } => names_one(text),
            _ => false,
        })
    }

    /// The template's rows laid out as the column of `sheet`, when it is a column.
    fn lay(&self, sheet: &Sheet, f: &Fields) -> Option<column::Laid> {
        let c = self.column.as_ref()?;
        areas(sheet, self)?;
        let rows: Vec<&Row> = self.objects.iter().filter_map(|o| if let Object::Row(r) = o { Some(r) } else { None }).collect();
        Some(column::lay(c, self.line_width, &rows, Rect::new(Point::ZERO, sheet.size), f))
    }

    pub fn parse(text: &str, path: &str) -> Result<Template, Error> {
        let (h, mut objects): (Header, Vec<Object>) = parse_doc(text, FORMAT, path)?;
        if h.name.trim().is_empty() {
            return Err(format_err(format!("{path}: the template has no name")));
        }
        objects.sort_by_key(Object::id);
        Ok(Template { coppercraft_logo: h.coppercraft_logo, block_bounds: h.block_bounds, name: h.name, description: h.description, margin: h.margin, strip: h.strip, zone: h.zone, frame_width: h.frame_width, line_width: h.line_width, outer_width: h.outer_width, zone_ticks: h.zone_ticks, altium: h.altium, column: h.column, objects })
    }

    /// The template as its canonical text.
    pub fn to_text(&self) -> Result<String, Error> {
        let mut doc = Doc::default();
        let t = self.clone();
        doc.header(&Header { coppercraft_logo: t.coppercraft_logo, block_bounds: t.block_bounds, format: FORMAT.into(), name: t.name, description: t.description, margin: t.margin, strip: t.strip, zone: t.zone, frame_width: t.frame_width, line_width: t.line_width, outer_width: t.outer_width, zone_ticks: t.zone_ticks, altium: t.altium, column: t.column })?;
        let mut objects = self.objects.clone();
        objects.sort_by_key(Object::id);
        for o in &objects {
            doc.raw(o)?;
        }
        Ok(doc.0)
    }

    /// The title block's extent, relative to the border's bottom right corner.
    pub fn block(&self) -> Rect {
        if let Some(bounds) = self.block_bounds {
            return bounds;
        }
        let mut r = Rect::EMPTY;
        for o in &self.objects {
            match o {
                Object::Line { a, b, .. } => {
                    r.add(*a);
                    r.add(*b);
                }
                Object::Rect { min, max, .. } | Object::Logo { min, max, .. } => {
                    r.add(*min);
                    r.add(*max);
                }
                Object::Text { .. } | Object::Row(_) => {}
            }
        }
        r
    }
}

/// The built-in templates.
pub fn built_in() -> Vec<Template> {
    // Parsed once: the sheet frame is drawn every frame and asks for its template each time.
    static PARSED: std::sync::OnceLock<Vec<Template>> = std::sync::OnceLock::new();
    PARSED.get_or_init(|| BUILT_IN.iter().map(|t| Template::parse(t, "built-in template").expect("built-in templates parse")).collect()).clone()
}

/// Every template a project can use: its own first, then the built-in ones it does not replace.
pub fn templates(project: &Project) -> Vec<Template> {
    let mut out = project.templates.to_vec();
    for t in built_in() {
        if !out.iter().any(|o| o.name.eq_ignore_ascii_case(&t.name)) {
            out.push(t);
        }
    }
    out
}

/// The template called `name` (any case; empty means [`DEFAULT`]), or `None` when there is none.
pub fn template(project: &Project, name: &str) -> Option<Template> {
    find(&templates(project), name).cloned()
}

/// Built-in templates that were renamed: the name saved sheets may still carry, and today's name.
const RENAMED: [(&str, &str); 1] = [("Altium Border", "Edge Border")];

/// The template called `name` in `list` (any case; empty means [`DEFAULT`]; a renamed built-in
/// template is still found by its old name, unless the list has one of that name).
pub fn find<'a>(list: &'a [Template], name: &str) -> Option<&'a Template> {
    let name = if name.trim().is_empty() { DEFAULT } else { name.trim() };
    let named = |n: &str| list.iter().find(|t| t.name.eq_ignore_ascii_case(n));
    named(name).or_else(|| RENAMED.iter().find(|(old, _)| old.eq_ignore_ascii_case(name)).and_then(|(_, new)| named(new)))
}

/// The templates in a project folder's `templates/` (a broken one is skipped with its error).
pub fn load_dir(dir: &std::path::Path) -> (Vec<Template>, Vec<String>) {
    let (mut out, mut errors) = (vec![], vec![]);
    let Ok(rd) = std::fs::read_dir(dir.join("templates")) else { return (out, errors) };
    let mut paths: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXT))).collect();
    paths.sort();
    for p in paths {
        match std::fs::read_to_string(&p).map_err(Error::from).and_then(|t| Template::parse(&t, &p.display().to_string())) {
            Ok(t) => out.push(t),
            Err(e) => errors.push(e.to_string()),
        }
    }
    (out, errors)
}

// ---- drawing

/// Colours of a frame on light paper.
pub const INK: u32 = 0x2B3038;
pub const LABEL: u32 = 0x7A818C;
pub const RULE: u32 = 0x8A9099;
pub const SHADE: u32 = 0xEEF0F3;

/// The font a frame's text is set in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Font {
    /// What the program uses for plain text: Helvetica in a PDF.
    #[default]
    Plain,
    /// Times, as Altium's zone labels.
    Serif,
    Inter,
}

/// The picture a logo box shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Art {
    /// The project's logo.
    Project,
    /// The project's logo, else CopperCraft's mark, on templates with one logo box (`coppercraft_logo`).
    ProjectOrLine,
    /// The project's logo, else CopperCraft's mark, in a title column.
    ProjectOrMark,
    /// CopperCraft's mark.
    Mark,
}

/// Something to paint, in sheet nanometres with Y up.
#[derive(Debug, Clone, PartialEq)]
pub enum Prim {
    Line { a: Point, b: Point, width: Coord, rgb: u32 },
    /// A box, filled when `fill` is set, outlined when `width` is above zero.
    Rect { min: Point, max: Point, width: Coord, rgb: u32, fill: Option<u32> },
    /// `height` is the cap height; `anchor` is the fraction of the text's width and height that
    /// sits on `at` ((0, 0) bottom left). Text wider than `fit` (when above zero) is drawn
    /// smaller so it fits.
    Text { text: String, at: Point, height: Coord, anchor: (f64, f64), bold: bool, rgb: u32, fit: Coord, font: Font },
    /// The project logo, scaled to fit the box and centred. `fallback` is drawn instead when the
    /// project has none.
    Logo { min: Point, max: Point, fallback: String, art: Art },
}

impl Prim {
    /// The same thing `by` further along.
    fn moved(mut self, by: Point) -> Prim {
        match &mut self {
            Prim::Line { a, b, .. } | Prim::Rect { min: a, max: b, .. } | Prim::Logo { min: a, max: b, .. } => {
                (*a, *b) = (*a + by, *b + by);
            }
            Prim::Text { at, .. } => *at = *at + by,
        }
        self
    }
}

/// The sheet's paper, its outer frame and its drawing border, or `None` when the sheet has no
/// size.
pub fn areas(sheet: &Sheet, t: &Template) -> Option<(Rect, Rect, Rect)> {
    if sheet.size.x <= 0 || sheet.size.y <= 0 {
        return None;
    }
    let paper = Rect::new(Point::ZERO, sheet.size);
    let mut outer = paper.inflate(-t.margin);
    // The sheet's own margin width replaces the template's zone strip.
    let strip = if sheet.frame.margin > 0 && t.strip > 0 { sheet.frame.margin } else { t.strip };
    let mut inner = outer.inflate(-strip);
    if let Some(c) = &t.column {
        // The column takes the right edge, where there are no zone letters.
        outer.max.x = c.band(paper).min.x;
        inner.max.x = outer.max.x - t.margin;
    }
    (!inner.is_empty()).then_some((paper, outer, inner))
}

/// Where a sheet's objects belong: inside the drawing border, outside the title block. `None`
/// when the sheet has no size. The second rect is the title block, empty when there is none.
pub fn drawing_area(project: &Project, sheet: &Sheet) -> Option<(Rect, Rect)> {
    let t = template(project, &sheet.template).unwrap_or_else(|| template(project, DEFAULT).expect("the default template is built in"));
    let (paper, _, inner) = areas(sheet, &t)?;
    if let Some(c) = &t.column {
        return Some((inner, c.band(paper)));
    }
    let b = t.block();
    let block = if b.is_empty() { b } else { Rect { min: b.min + pt(inner.max.x, inner.min.y), max: b.max + pt(inner.max.x, inner.min.y) } };
    Some((inner, block))
}

/// The box an item covers on its sheet (empty for a free shape).
pub fn item_box(item: &crate::sch::Item) -> Rect {
    use crate::sch::{Kind, LabelPlace, Shape, label_rect, upright};
    let at = |q: Point, d: Coord| Rect::new(q, q).inflate(d);
    match &item.kind {
        Kind::Component(c) => {
            let mut r = Rect::new(c.placement.at, c.placement.at);
            for pin in c.symbol.pins.iter().filter(|pin| !pin.hidden && (pin.part == 0 || pin.part == c.part)) {
                r.add(c.placement.apply(pin.at));
                r.add(c.placement.apply(pin.hot()));
            }
            r = r.union(crate::sch::body_box(c));
            for t in c.symbol.shapes.iter().filter_map(|s| if let Shape::Text(t) = s { Some(t) } else { None }) {
                // The designator's placeholder is not drawn; the part's own label is.
                if !t.text.is_empty() && !t.text.contains(".Designator") {
                    let (angle, anchor) = upright(c.placement.angle(t.angle), justify_anchor(t.justify));
                    r = r.union(label_rect(&LabelPlace { text: t.text.clone(), at: c.placement.apply(t.at), anchor, size: crate::sch_look::text_height(t.size), angle, flipped: false }));
                }
            }
            r
        }
        Kind::Wire { points, .. } | Kind::Bus { points, .. } | Kind::SignalHarness { points, .. } => points.iter().copied().collect(),
        Kind::HarnessConnector(c) => Rect::new(c.at, c.at + pt(c.size.x, -c.size.y)),
        Kind::NetLabel(l) => l.rect(),
        Kind::PowerPort(p) => Rect::new(p.at, Point::polar(p.at, 5_080_000, p.angle)).inflate(1_270_000),
        Kind::Junction { at: q } | Kind::NoErc { at: q, .. } => at(*q, 1_270_000),
        Kind::BusEntry { a, b } => Rect::new(*a, *b),
        Kind::Port(p) => crate::sch::port_box(p),
        Kind::SheetSymbol(s) => Rect::new(s.at, s.at + pt(s.size.x, -s.size.y)),
        Kind::Text(t) => crate::sch::label_rect_font(&t.font, &t.place()),
        Kind::Shape(_) => Rect::EMPTY,
        Kind::TextFrame(f) => Rect::new(f.a, f.b),
        Kind::ParameterSet(p) => at(p.at, 2_540_000),
        Kind::CompileMask { .. } => Rect::EMPTY,
        Kind::Blanket(b) => b.bbox(),
        Kind::Image(m) => Rect::new(m.a, m.b),
    }
}

/// What to call an item in a message: "R1", "net label SDA", "a wire".
pub fn item_name(item: &crate::sch::Item) -> String {
    use crate::sch::Kind;
    match &item.kind {
        Kind::Component(c) => c.designator.clone(),
        Kind::NetLabel(l) => format!("net label {}", l.text),
        Kind::PowerPort(p) => format!("power port {}", p.net),
        Kind::Port(p) => format!("port {}", p.name),
        Kind::SheetSymbol(s) => format!("sheet symbol {}", s.name),
        Kind::Text(t) => format!("text \"{}\"", t.text),
        Kind::Wire { .. } => "a wire".into(),
        Kind::Bus { .. } => "a bus".into(),
        Kind::BusEntry { .. } => "a bus entry".into(),
        Kind::Junction { .. } => "a junction".into(),
        Kind::NoErc { .. } => "a No ERC mark".into(),
        Kind::HarnessConnector(c) => format!("harness connector {}", c.type_name),
        Kind::SignalHarness { .. } => "a signal harness".into(),
        Kind::Shape(_) => "a shape".into(),
        Kind::TextFrame(f) if f.note => "a note".into(),
        Kind::TextFrame(_) => "a text frame".into(),
        Kind::ParameterSet(p) => format!("parameter set {}", p.name),
        Kind::CompileMask { .. } => "a compile mask".into(),
        Kind::Blanket(b) => format!("blanket {}", b.name),
        Kind::Image(_) => "an image".into(),
    }
}

/// The rectangle a frame's zones divide, and how many there are across and down. Altium divides
/// its outer line by paper (its long side): A4 4 by 4, A3 8 by 4, A2 12 by 8, A1 16 by 8, A0 24
/// by 16; other frames divide the border into zones about `zone` long.
fn zones(sheet: &Sheet, t: &Template, outer: Rect, inner: Rect) -> (Rect, usize, usize) {
    if !t.altium {
        let count = |len: Coord, own: u32| if own > 0 { own as usize } else { ((len as f64 / t.zone as f64).round() as usize).max(2) };
        return (inner, count(inner.width(), sheet.frame.x_zones), count(inner.height(), sheet.frame.y_zones));
    }
    let (a, b) = match sheet.size.x.max(sheet.size.y) {
        ..=300_000_000 => (4, 4),
        ..=430_000_000 => (8, 4),
        ..=600_000_000 => (12, 8),
        ..=850_000_000 => (16, 8),
        _ => (24, 16),
    };
    let (a, b) = if sheet.size.x >= sheet.size.y { (a, b) } else { (b, a) };
    let own = |own: u32, usual: usize| if own > 0 { own as usize } else { usual };
    (outer, own(sheet.frame.x_zones, a), own(sheet.frame.y_zones, b))
}

/// Zone letters down the side: A at the top, skipping I and O.
pub fn zone_letter(i: usize) -> String {
    const L: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    let mut n = i;
    let mut out = Vec::new();
    loop {
        out.push(L[n % L.len()]);
        if n < L.len() {
            break;
        }
        n = n / L.len() - 1;
    }
    out.reverse();
    out.into_iter().map(char::from).collect()
}

/// The zone of `p` on sheet `index` as its frame marks it, column number then row letter (`2B`);
/// None when the frame has no zones or `p` is outside the border.
pub fn zone_at(project: &Project, index: usize, p: Point) -> Option<String> {
    let sheet = project.sheets.get(index)?;
    let t = template(project, &sheet.template).or_else(|| template(project, DEFAULT))?;
    let (_, _, inner) = areas(sheet, &t)?;
    if t.strip <= 0 || t.zone <= 0 || !inner.contains(p) {
        return None;
    }
    let (_, outer, _) = areas(sheet, &t)?;
    let (zoned, nx, ny) = zones(sheet, &t, outer, inner);
    let at = |off: Coord, len: Coord, n: usize| ((off as i128 * n as i128 / len.max(1) as i128) as usize).min(n - 1);
    let (i, j) = (at(p.x - zoned.min.x, zoned.width(), nx), at(zoned.max.y - p.y, zoned.height(), ny));
    Some(format!("{}{}", i + 1, zone_letter(j)))
}

/// The frame of sheet `index` of `project`: what to paint, in sheet coordinates.
pub fn draw(project: &Project, index: usize) -> Vec<Prim> {
    let Some(sheet) = project.sheets.get(index) else { return vec![] };
    let Some(t) = template(project, &sheet.template).or_else(|| template(project, DEFAULT)) else { return vec![] };
    draw_with(sheet, &t, &Fields::of(project, index))
}

/// Project artwork takes precedence over the logo selected by the template.
pub fn logo_png(project_logo: &[u8], art: Art) -> &[u8] {
    match art {
        Art::Project | Art::ProjectOrLine | Art::ProjectOrMark if !project_logo.is_empty() => project_logo,
        Art::Project => &[],
        // Black, so it prints the same on any printer. Sheets name it and never hold a copy.
        Art::ProjectOrLine | Art::ProjectOrMark | Art::Mark => include_bytes!("../../../templates/sheets/logo-mono-256.png"),
    }
}

/// The usual colour of a sheet's paper on screen and in pictures.
pub const PAPER: u32 = 0xFFFCF8;

/// The colour of a sheet's paper: its own Sheet Color, else [`PAPER`].
pub fn paper_color(sheet: &Sheet) -> u32 {
    sheet.frame.sheet_color.unwrap_or(PAPER)
}

/// What the title block of sheet `index` leaves out or shortens for want of room, in plain words.
pub fn cuts(project: &Project, index: usize) -> Vec<String> {
    let Some(sheet) = project.sheets.get(index) else { return vec![] };
    template(project, &sheet.template).and_then(|t| t.lay(sheet, &Fields::of(project, index))).map_or_else(Vec::new, |l| l.cut)
}

/// A sheet's frame from template `t` with fields `f`.
pub fn draw_with(sheet: &Sheet, t: &Template, f: &Fields) -> Vec<Prim> {
    let Some((_, outer, inner)) = areas(sheet, t) else { return vec![] };
    let mut out = vec![];
    let usual = if t.altium { (0, 0, 0) } else { (INK, RULE, t.column.as_ref().map_or(LABEL, |c| c.zones)) };
    let (ink, rule, tag) = sheet.frame.border_color.map_or(usual, |c| (c, c, c));
    let rect = |min: Point, max: Point, width: Coord| Prim::Rect { min, max, width, rgb: ink, fill: None };
    if t.frame_width > 0 && !sheet.frame.hide_border {
        if t.strip > 0 {
            let w = if t.outer_width > 0 { t.outer_width } else { t.frame_width };
            out.push(Prim::Rect { min: outer.min, max: outer.max, width: w, rgb: if t.outer_width > 0 { rule } else { ink }, fill: None });
        }
        out.push(rect(inner.min, inner.max, t.frame_width));
    }
    // A zone divider: from the outer line towards the border, the whole strip or a tick.
    let tick = if t.zone_ticks > 0 { t.zone_ticks.min(t.strip) } else { t.strip };
    if t.strip > 0 && t.zone > 0 && !sheet.frame.hide_zones {
        let (zoned, nx, ny) = zones(sheet, t, outer, inner);
        let (h, font) = match &t.column {
            Some(_) => (t.strip / 3, Font::Inter),
            None if t.altium => ((t.strip * 3 / 10).max(mm(1.0)), Font::Serif),
            None => ((t.strip * 2 / 5).max(mm(1.0)), Font::Plain),
        };
        let label = |text: String, at: Point| Prim::Text { text, at, height: h, anchor: (0.5, 0.5), bold: false, rgb: tag, fit: 0, font };
        let mid = |a: Coord, b: Coord| (a + b) / 2;
        for i in 0..nx {
            let (x0, x1) = (zoned.min.x + zoned.width() * i as Coord / nx as Coord, zoned.min.x + zoned.width() * (i + 1) as Coord / nx as Coord);
            if i > 0 && t.column.is_none() {
                for (a, b) in [(outer.max.y, outer.max.y - tick), (outer.min.y, outer.min.y + tick)] {
                    out.push(Prim::Line { a: pt(x0, a), b: pt(x0, b), width: t.line_width, rgb: rule });
                }
            }
            out.push(label((i + 1).to_string(), pt(mid(x0, x1), mid(outer.max.y, inner.max.y))));
            out.push(label((i + 1).to_string(), pt(mid(x0, x1), mid(inner.min.y, outer.min.y))));
        }
        for j in 0..ny {
            // Letters run from the top down.
            let (y1, y0) = (zoned.max.y - zoned.height() * j as Coord / ny as Coord, zoned.max.y - zoned.height() * (j + 1) as Coord / ny as Coord);
            if j > 0 && t.column.is_none() {
                for (a, b) in [(outer.min.x, outer.min.x + tick), (outer.max.x, outer.max.x - tick)] {
                    out.push(Prim::Line { a: pt(a, y1), b: pt(b, y1), width: t.line_width, rgb: rule });
                }
            }
            out.push(label(zone_letter(j), pt(mid(outer.min.x, inner.min.x), mid(y0, y1))));
            if t.column.is_none() {
                out.push(label(zone_letter(j), pt(mid(inner.max.x, outer.max.x), mid(y0, y1))));
            }
        }
    }
    out.extend(t.lay(sheet, f).into_iter().flat_map(|l| l.prims));
    let o = pt(inner.max.x, inner.min.y);
    let block = t.block();
    if !block.is_empty() {
        // The block's paper shows through: nothing on the sheet is drawn under it by the frame.
        out.insert(0, Prim::Rect { min: block.min + o, max: block.max + o, width: 0, rgb: INK, fill: Some(paper_color(sheet)) });
    }
    for obj in &t.objects {
        match obj {
            // A single point can reserve space in the title block without drawing ink.
            Object::Line { a, b, .. } => out.push(Prim::Line { a: *a + o, b: *b + o, width: t.line_width, rgb: RULE }),
            Object::Rect { min, max, shade, .. } => {
                let outline = *min == block.min && *max == block.max;
                out.push(Prim::Rect { min: *min + o, max: *max + o, width: if outline && t.frame_width > 0 { t.frame_width } else { t.line_width }, rgb: if outline { INK } else { RULE }, fill: shade.then_some(SHADE) });
            }
            Object::Text { at, text, size, justify, style, fit, .. } => {
                let text = f.fill(text);
                if text.trim().is_empty() {
                    continue;
                }
                let (bold, rgb) = match style {
                    Style::Label => (true, LABEL),
                    Style::Caption => (false, INK),
                    Style::Value => (false, INK),
                    Style::Strong => (true, INK),
                };
                let text = if *style == Style::Label { text.to_uppercase() } else { text };
                out.push(Prim::Text { text, at: *at + o, height: *size, anchor: justify_anchor(*justify), bold, rgb, fit: *fit, font: Font::Plain });
            }
            Object::Logo { min, max, .. } => out.push(Prim::Logo { min: *min + o, max: *max + o, fallback: f.get("Company").unwrap_or("").to_string(), art: t.art() }),
            Object::Row(_) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_ins_are_canonical() {
        for (text, t) in BUILT_IN.iter().zip(built_in()) {
            assert_eq!(&t.to_text().unwrap(), text, "{} is not in canonical form", t.name);
        }
        let names: Vec<String> = built_in().into_iter().map(|t| t.name).collect();
        assert!(names.contains(&DEFAULT.to_string()));
    }

    #[test]
    fn a_sheet_sits_one_level_under_the_sheet_that_uses_it() {
        use crate::{Id, sch};
        let mut p = Project::default();
        // Spare is used by no sheet, Child by Top, and Grandchild by Child.
        for (name, uses) in [("Grandchild", ""), ("Spare", ""), ("Top", "Child"), ("Child", "Grandchild")] {
            let mut sheet = sch::Sheet { name: name.into(), ..Default::default() };
            if !uses.is_empty() {
                let kind = sch::Kind::SheetSymbol(sch::SheetSymbol { name: uses.into(), ..Default::default() });
                sheet.items.push(sch::Item { id: Id::default(), origin: None, style: Default::default(), kind }.into());
            }
            p.sheets.push(sheet.into());
        }
        assert_eq!(sheet_tree(&p), [(1, 0), (2, 0), (3, 1), (0, 2)]);
        assert_eq!(sheet_order(&p), [1, 2, 3, 0]);
    }

    #[test]
    fn papers_by_name_and_size() {
        assert_eq!(paper_named("letter").unwrap().name, "A");
        assert_eq!(paper_named("ANSI B").unwrap().name, "B");
        assert_eq!(paper_named("a3").unwrap().width, mm(420.0));
        assert!(paper_named("A5").is_none());
        // The old mil sizes still read as their paper.
        assert_eq!(paper_of(pt(crate::geom::mil(11693.0), crate::geom::mil(8268.0))).unwrap().name, "A4");
        assert_eq!(paper_of(pt(mm(210.0), mm(297.0))).unwrap().name, "A4");
        assert_eq!(Orientation::of(pt(mm(210.0), mm(297.0))), Orientation::Portrait);
    }

    #[test]
    fn a_renamed_template_is_found_by_its_old_name() {
        let list = built_in();
        assert_eq!(find(&list, "Altium Border").map(|t| t.name.as_str()), Some("Edge Border"), "a sheet saved before the rename keeps its border");
        assert_eq!(find(&list, "altium border").map(|t| t.name.as_str()), Some("Edge Border"));
        let mut own = list.clone();
        own.insert(0, Template { name: "Altium Border".into(), margin: 1, ..list[0].clone() });
        assert_eq!(find(&own, "Altium Border").map(|t| t.margin), Some(1), "a project's own template of that name wins");
        assert!(find(&list, "No Such Border").is_none());
    }

    #[test]
    fn altium_border_is_black_with_altium_zone_counts() {
        let mut p = Project::new("Lamp");
        p.sheets.push(Sheet { name: "A".into(), file: "A.ccsch".into(), size: pt(mm(420.0), mm(297.0)), template: "Edge Border".into(), ..Default::default() }.into());
        let prims = draw(&p, 0);
        let digits = prims.iter().filter(|q| matches!(q, Prim::Text { text, font: Font::Serif, .. } if text.parse::<u32>().is_ok())).count();
        assert_eq!(digits, 16, "A3 has 8 zones across, on the top and bottom");
        let letters = prims.iter().filter(|q| matches!(q, Prim::Text { text, font: Font::Serif, .. } if text.parse::<u32>().is_err())).count();
        assert_eq!(letters, 8, "and 4 down, on both sides");
        // Altium prints an A4 sheet with 4 by 4 zones, dividing the whole outer line evenly.
        p.sheets[0].size = pt(mm(297.0), mm(210.0));
        let a4 = draw(&p, 0);
        let across = a4.iter().filter(|q| matches!(q, Prim::Text { text, font: Font::Serif, .. } if text.parse::<u32>().is_ok())).count();
        assert_eq!(across, 8);
        assert!(prims.iter().all(|q| match q { Prim::Line { rgb, .. } | Prim::Rect { rgb, .. } | Prim::Text { rgb, .. } => *rgb == 0, _ => true }), "frame ink is black");
    }

    #[test]
    fn fields_fill_and_override() {
        let mut p = Project::new("Lamp");
        p.stamp = Stamp { revision: "abc1234".into(), date: "2026-12-20".into(), ..Default::default() };
        p.params.push(crate::Param { name: "Company".into(), value: "Acme".into() });
        p.params.push(crate::Param { name: "Drawn By".into(), value: "TH".into() });
        for n in ["Main", "Power"] {
            p.sheets.push(Sheet { name: n.into(), file: format!("{n}.ccsch"), size: pt(mm(297.0), mm(210.0)), template: "CopperCraft".into(), ..Default::default() }.into());
        }
        p.sheets[1].params.push(crate::Param { name: "Rev".into(), value: "B".into() });
        let f = Fields::of(&p, 1);
        assert_eq!(f.fill("Sheet {SheetNumber} of {SheetTotal}"), "Sheet 2 of 2");
        assert_eq!(f.fill("{Title} {Revision} {DrawnBy} {company} {Date} {File} {Nope}"), "Power B TH Acme 2026-12-20 Power.ccsch ");
        assert_eq!(Fields::of(&p, 0).get("Revision"), Some("abc1234"));
        let prims = draw(&p, 0);
        let texts: Vec<&str> = prims.iter().filter_map(|q| if let Prim::Text { text, .. } = q { Some(text.as_str()) } else { None }).collect();
        for want in ["Main", "abc1234", "Main.ccsch", "A4  |  1 / 2", "DOCUMENT"] {
            assert!(texts.contains(&want), "{want} missing from {texts:?}");
        }
        // With no logo the company name fills the logo slot.
        assert!(prims.iter().any(|q| matches!(q, Prim::Logo { fallback, .. } if fallback == "Acme")));
        // The CopperCraft template omits the reference grid.
        assert_eq!(texts.iter().filter(|t| **t == "5").count(), 0);
        assert!(!texts.contains(&"6") && !texts.contains(&"E"));
        assert_eq!(prims.iter().filter(|q| matches!(q, Prim::Line { .. })).count(), 1);
        // Everything lies on the paper.
        for q in &prims {
            if let Prim::Line { a, b, .. } = q {
                for c in [a, b] {
                    assert!(Rect::new(Point::ZERO, p.sheets[0].size).contains(*c));
                }
            }
        }
    }

    #[test]
    fn every_template_frames_every_paper() {
        for t in built_in() {
            for paper in &PAPERS {
                for o in [Orientation::Landscape, Orientation::Portrait] {
                    let sheet = Sheet { name: "S".into(), size: paper_size(paper, o), template: t.name.clone(), ..Default::default() };
                    let prims = draw_with(&sheet, &t, &Fields::default());
                    let what = format!("{} on {} {}", t.name, paper.name, o.name());
                    let paper_r = Rect::new(Point::ZERO, sheet.size);
                    let (_, _, inner) = areas(&sheet, &t).expect("has a drawing area");
                    let b = t.block();
                    if t.frame_width > 0 {
                        assert!(prims.iter().any(|q| matches!(q, Prim::Rect { min, max, width, .. } if *width > 0 && *min == inner.min && *max == inner.max)), "{what}: no border");
                    }
                    // The title block fits inside the border with room left to draw in.
                    assert!(b.is_empty() || (b.width() < inner.width() && b.height() < inner.height()), "{what}: the title block does not fit");
                    for q in &prims {
                        let pts: Vec<Point> = match q {
                            Prim::Line { a, b, .. } => vec![*a, *b],
                            Prim::Rect { min, max, .. } | Prim::Logo { min, max, .. } => vec![*min, *max],
                            Prim::Text { at, .. } => vec![*at],
                        };
                        assert!(pts.iter().all(|c| paper_r.contains(*c)), "{what}: {q:?} is off the paper");
                    }
                }
            }
        }
    }

    #[test]
    fn standard_is_the_default_and_coppercraft_remains_available() {
        let mut p = Project::new("Lamp");
        p.stamp = Stamp { revision: "abc1234".into(), date: "2026-12-20".into(), ..Default::default() };
        p.params.extend([("Company", "Acme"), ("Rev1", "A"), ("Rev1 Date", "2026-11-01"), ("Rev1 Note", "First issue"), ("Rev1 By", "AD")].map(|(n, v)| crate::Param { name: n.into(), value: v.into() }));
        p.sheets.push(Sheet { name: "Power".into(), file: "Power.ccsch".into(), size: pt(mm(420.0), mm(297.0)), template: "CopperCraft".into(), ..Default::default() }.into());
        p.sheets[0].params.extend([("Title", "Power supply"), ("Number", "DOC-7"), ("Drawn By", "AD"), ("Checked By", "JS")].map(|(n, v)| crate::Param { name: n.into(), value: v.into() }));
        let texts: Vec<String> = draw(&p, 0).into_iter().filter_map(|q| if let Prim::Text { text, .. } = q { Some(text) } else { None }).collect();
        for want in ["Power supply", "DOC-7", "abc1234", "A3  |  1 / 1", "AD", "JS", "2026-12-20", "Power.ccsch", "Lamp", "First issue", "DRAWN BY"] {
            assert!(texts.iter().any(|t| t == want), "{want} missing from {texts:?}");
        }
        assert!(texts.iter().any(|t| t.contains("2026-11-01")));
        let block = template(&p, "CopperCraft").unwrap().block();
        assert_eq!(block.width(), mm(50.0));
        assert_eq!(block.height(), mm(150.0));
        assert_eq!(block.max.x, 0);
        assert!(draw(&p, 0).iter().any(|q| matches!(q, Prim::Logo { fallback, .. } if fallback == "Acme")));
        // Standard is Altium's title block, captions as written.
        p.sheets[0].template.clear();
        assert_eq!(template(&p, "").unwrap().name, "Standard");
        assert!(template(&p, "").unwrap().logo(&[]).is_empty());
        let texts: Vec<String> = draw(&p, 0).into_iter().filter_map(|q| if let Prim::Text { text, .. } = q { Some(text) } else { None }).collect();
        for want in ["Title", "Size", "Number", "Revision", "Drawn By:", "Power supply", "A3", "DOC-7"] {
            assert!(texts.iter().any(|t| t == want), "{want} missing from {texts:?}");
        }
    }

    #[test]
    fn zone_letters_skip_i_and_o() {
        let l: Vec<String> = (0..16).map(zone_letter).collect();
        assert_eq!(l.join(""), "ABCDEFGHJKLMNPQR");
    }

    #[test]
    fn zone_letters_continue_past_600_zones() {
        assert_eq!([24, 599, 600].map(zone_letter), ["AA".to_string(), "ZZ".into(), "AAA".into()]);
        let project = Project::default();
        let t = template(&project, DEFAULT).unwrap();
        let sheet = Sheet { size: pt(280_000_000, 200_000_000), frame: crate::sch::SheetFrame { y_zones: 601, ..Default::default() }, ..Default::default() };
        assert!(draw_with(&sheet, &t, &Fields::default()).iter().any(|p| matches!(p, Prim::Text { text, .. } if text == "AAA")));
    }

    #[test]
    fn component_box_covers_every_shape_of_its_symbol() {
        use crate::sch::{Component, Item, Kind, Shape, Symbol, Text};
        let make = |shapes: Vec<Shape>| -> Item {
            let symbol = Symbol { shapes, ..Default::default() };
            let c = Component { designator: "U1".into(), part: 1, part_count: 1, placement: Default::default(), symbol, lib_ref: "U".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
            Item { id: Id(1), origin: None, style: Default::default(), kind: Kind::Component(c) }
        };
        let points = vec![pt(10_000_000, 10_000_000), pt(12_000_000, 4_000_000)];
        let arc = crate::geom::Arc { centre: pt(0, 0), radius: 8_000_000, start: 0.0, sweep: 90.0 };
        let shapes = vec![
            Shape::Polyline { points: points.clone(), width: 100_000 },
            Shape::Polygon { points: points.clone(), width: 100_000, filled: true },
            Shape::Bezier { points: points.clone(), width: 100_000 },
            Shape::Ellipse { centre: pt(10_000_000, 6_000_000), radius: pt(2_000_000, 3_000_000), width: 100_000, filled: true },
            Shape::Arc { arc, width: 100_000 },
        ];
        for shape in shapes {
            let want = shape.bbox();
            let r = item_box(&make(vec![shape]));
            assert!(r.contains(want.min) && r.contains(want.max), "{r:?} misses {want:?}");
        }
        let text = Text { at: pt(10_000_000, 10_000_000), text: "OUT".into(), size: 2_000_000, angle: 0.0, justify: Default::default(), font: Default::default() };
        let want = crate::sch::label_rect(&text.place());
        let r = item_box(&make(vec![Shape::Text(text)]));
        assert!(r.contains(want.min) && r.contains(want.max), "{r:?} misses {want:?}");
    }

    #[test]
    fn item_box_uses_a_ports_shape_and_text_size_and_angle() {
        use crate::sch::{Item, Kind, Label, Port, Text};
        let make = |kind: Kind| Item { id: Id(1), origin: None, style: Default::default(), kind };
        let port = Port { at: pt(mm(290.0), mm(10.0)), name: "P".into(), width: mm(20.0), height: mm(2.0), vertical: true, ..Default::default() };
        let b = item_box(&make(Kind::Port(port.clone())));
        assert_eq!(b, crate::sch::port_box(&port));
        assert!(b.max.x <= mm(291.0), "{b:?}");
        let label = Label { at: pt(mm(10.0), mm(10.0)), text: "SIG".into(), angle: 90.0, size: mm(2.0), font: Default::default(), justify: Default::default() };
        assert_eq!(item_box(&make(Kind::NetLabel(label.clone()))), label.rect());
        let text = Text { at: pt(mm(10.0), mm(10.0)), text: "WIDE TEXT".into(), size: mm(3.0), angle: 90.0, justify: Default::default(), font: Default::default() };
        assert_eq!(item_box(&make(Kind::Text(text.clone()))), crate::sch::label_rect_font(&text.font, &text.place()));
    }

    #[test]
    fn only_templates_with_a_place_for_notes_show_them() {
        let list = built_in();
        let shows = |name: &str| find(&list, name).unwrap().shows_notes();
        assert!(shows("Column"));
        assert!(!shows("CopperCraft") && !shows("Standard") && !shows("None"));
        let mut t = find(&list, "Standard").unwrap().clone();
        let note_text = |text: &str| Object::Text { id: Id::default(), at: Point::ZERO, text: text.into(), size: 1, justify: Default::default(), style: Default::default(), fit: 0 };
        t.objects.push(note_text("{Note1}"));
        assert!(t.shows_notes(), "a text with the first note is a place for notes");
        t.objects.pop();
        t.objects.push(note_text("{Notes}"));
        assert!(!t.shows_notes(), "an unnumbered field is not a note");
    }
}

#[cfg(test)]
mod sheet_frame_tests {
    use super::*;

    #[test]
    fn the_title_block_uses_the_sheets_paper_colour() {
        let project = Project::default();
        let t = template(&project, DEFAULT).unwrap();
        assert!(!t.block().is_empty(), "the default template has a title block");
        for (colour, want) in [(None, PAPER), (Some(0xF0F8FF), 0xF0F8FF)] {
            let mut sheet = Sheet { size: pt(280_000_000, 200_000_000), ..Default::default() };
            sheet.frame.sheet_color = colour;
            let (_, block) = drawing_area(&project, &sheet).unwrap();
            let fill = draw_with(&sheet, &t, &Fields::default()).into_iter().find_map(|p| match p {
                Prim::Rect { min, max, width: 0, fill, .. } if min == block.min && max == block.max => fill,
                _ => None,
            });
            assert_eq!(fill, Some(want), "the title block's fill follows the sheet colour");
        }
    }

    #[test]
    fn a_sheet_sets_its_own_zones_margin_and_border_colour() {
        let project = Project::default();
        let t = template(&project, DEFAULT).unwrap();
        let mut sheet = Sheet { size: pt(280_000_000, 200_000_000), ..Default::default() };
        let numbers = |sheet: &Sheet| draw_with(sheet, &t, &Fields::default()).iter().filter(|p| matches!(p, Prim::Text { text, .. } if text.parse::<u32>().is_ok() && text.len() < 3)).count();
        let own = numbers(&sheet);
        sheet.frame = crate::sch::SheetFrame { x_zones: 6, y_zones: 4, margin: 8_000_000, border_color: Some(0x112233), ..Default::default() };
        // Six zones across, labelled top and bottom.
        assert_eq!(numbers(&sheet), 12, "was {own} from the template");
        let (_, outer, inner) = areas(&sheet, &t).unwrap();
        assert_eq!(outer.min.x + 8_000_000, inner.min.x);
        assert!(draw_with(&sheet, &t, &Fields::default()).iter().any(|p| matches!(p, Prim::Rect { rgb: 0x112233, .. })));
    }
}

#[cfg(test)]
mod logo_tests {
    use super::*;

    #[test]
    fn bundled_logo_is_opt_in_and_project_logo_wins() {
        let copper = template(&Project::default(), "CopperCraft").unwrap();
        assert!(copper.logo(&[]).starts_with(b"\x89PNG"));
        assert_eq!(copper.logo(b"uploaded"), b"uploaded");
        let roundtrip = Template::parse(&copper.to_text().unwrap(), "test").unwrap();
        assert!(roundtrip.coppercraft_logo);
        assert_eq!(roundtrip.block_bounds, Some(Rect::new(pt(-50_000_000, 0), pt(0, 150_000_000))));
        assert_eq!(roundtrip.block_bounds, Some(roundtrip.block()));
        let mut custom = copper.clone();
        custom.coppercraft_logo = false;
        assert!(custom.logo(&[]).is_empty());
        assert_eq!(custom.logo(b"uploaded"), b"uploaded");
        let legacy = copper.to_text().unwrap().replace("\"coppercraft_logo\":true,", "");
        assert!(!Template::parse(&legacy, "test").unwrap().coppercraft_logo);
    }
}
