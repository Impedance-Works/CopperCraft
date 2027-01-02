//! SchDoc into a [`Sheet`]. Altium stores a component's pins and graphics in sheet space; they
//! are moved into the symbol's own frame here.

use crate::{id, origin};
use coppercraft_altium::sch::{Record, RecordType as T, SchDoc, mil_e5_to_nm};
use coppercraft_model::geom::{Arc, Placement, Point, mil, pt};
use coppercraft_model::sch::*;
use crate::pictures;
use coppercraft_model::pcb::TextFont;
use coppercraft_model::{Param, Project};
use std::collections::{BTreeMap, BTreeSet, HashMap};

fn c(r: &Record, k: &str) -> i64 {
    r.coord(k).map(mil_e5_to_nm).unwrap_or(0)
}

fn at(r: &Record) -> Point {
    pt(c(r, "LOCATION.X"), c(r, "LOCATION.Y"))
}

fn corner(r: &Record) -> Point {
    pt(c(r, "CORNER.X"), c(r, "CORNER.Y"))
}

fn int(r: &Record, k: &str) -> i64 {
    r.get_i64(k).unwrap_or(0)
}

fn flag(r: &Record, k: &str) -> bool {
    r.get_bool(k).unwrap_or(false)
}

fn text(r: &Record, k: &str) -> String {
    r.get_str(k).unwrap_or_default()
}

/// Whether `i` is a wire or bus with points that imports before [`POINTS_REV`] may not have read.
pub(crate) fn has_unread_points(i: &Item) -> bool {
    matches!(&i.kind, Kind::Wire { points, .. } | Kind::Bus { points, .. } if points.len() > coppercraft_altium::sch::PLAIN_POINTS || points.iter().any(|p| p.x == 0 || p.y == 0))
}

fn vertices(r: &Record) -> Vec<Point> {
    r.vertices().into_iter().map(|(x, y)| pt(mil_e5_to_nm(x), mil_e5_to_nm(y))).collect()
}

/// A wire or bus's width and colour, recorded only when they differ from Altium's
/// defaults (`default_width`, and dark blue, 0x800000 as BGR).
fn line_style(r: &Record, default_width: i64) -> coppercraft_model::sch::LineStyle {
    use coppercraft_model::sch::{LineStyle, LineWidth};
    let w = int(r, "LINEWIDTH").clamp(0, 3);
    let c = int(r, "COLOR");
    LineStyle {
        width: (w != default_width).then(|| LineWidth::ALL[w as usize]),
        color: (c != 0x80_0000 && c != 0).then(|| (((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff)) as u32),
    }
}

/// The LINEWIDTH and COLOR (BGR) fields a wire or bus style is written with: the inverse of
/// [`line_style`], with the same defaults (`default_width` and dark blue).
pub(crate) fn line_fields(style: &coppercraft_model::sch::LineStyle, default_width: i64) -> (i64, i64) {
    use coppercraft_model::sch::LineWidth;
    let w = style.width.map_or(default_width, |w| LineWidth::ALL.iter().position(|x| *x == w).unwrap_or(0) as i64);
    let c = style.color.map_or(0x80_0000, |c| (((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff)) as i64);
    (w, c)
}

/// The default LINEWIDTH of a wire (Small) and of a bus (Large).
pub(crate) const WIRE_WIDTH: i64 = 1;
pub(crate) const BUS_WIDTH: i64 = 3;

/// Altium line widths: smallest, small, medium, large.
fn width(r: &Record) -> i64 {
    mil([1.0, 10.0, 30.0, 50.0][int(r, "LINEWIDTH").clamp(0, 3) as usize])
}

fn norm(a: f64) -> f64 {
    a.rem_euclid(360.0)
}

/// Sheet-space geometry into a symbol's frame: the inverse of the component's placement.
struct Frame(Placement);

impl Frame {
    const SHEET: Frame = Frame(Placement { at: Point::ZERO, rotation: 0.0, mirror: false });
    fn p(&self, q: Point) -> Point {
        self.0.unapply(q)
    }
    fn angle(&self, a: f64) -> f64 {
        let d = a - self.0.rotation;
        norm(if self.0.mirror { 180.0 - d } else { d })
    }
    /// Text stays readable: it turns with the part but is not mirrored.
    fn text_angle(&self, a: f64) -> f64 {
        norm(a - self.0.rotation)
    }
    fn swaps(&self) -> bool {
        (self.0.rotation.rem_euclid(180.0) - 90.0).abs() < 1.0
    }
}

pub(crate) struct Fonts {
    table: Vec<(i64, TextFont)>,
    /// Which entries are underlined.
    underlined: Vec<bool>,
    system: i64,
}

/// The font table of a sheet (or library) header record: each font's size in points and its
/// nearest bundled family ([`crate::family_of`]), bold and italic.
pub(crate) fn fonts(head: Option<&Record>) -> Fonts {
    Fonts {
        system: head.map_or(1, |h| int(h, "SYSTEMFONT").max(1)),
        underlined: head.map(|h| (1..=h.count("FONTIDCOUNT")).map(|i| h.get_bool(&format!("UNDERLINE{i}")).unwrap_or(false)).collect()).unwrap_or_default(),
        table: head.map(|h| {
            (1..=h.count("FONTIDCOUNT"))
                .map(|i| {
                    let name = h.get_str(&format!("FONTNAME{i}")).unwrap_or_else(|| "Times New Roman".into());
                    let style = |k: &str| h.get_bool(&format!("{k}{i}")).unwrap_or(false);
                    (h.get_i64(&format!("SIZE{i}")).unwrap_or(10), TextFont::TrueType { family: crate::family_of(&name).into(), bold: style("BOLD"), italic: style("ITALIC") })
                })
                .collect()
        })
        .unwrap_or_default(),
    }
}

impl Fonts {
    fn entry(&self, r: &Record) -> Option<&(i64, TextFont)> {
        self.table.get(int(r, "FONTID").max(1) as usize - 1)
    }

    fn underlined(&self, r: &Record) -> bool {
        self.underlined.get(int(r, "FONTID").max(1) as usize - 1).copied().unwrap_or(false)
    }

    /// Text height for font `FONTID`: Altium sizes are points at 10 mil a unit, about 10 mil a point.
    fn size(&self, r: &Record) -> i64 {
        mil(self.entry(r).map_or(10, |e| e.0) as f64 * 10.0)
    }

    /// The font `FONTID` names, so imported text keeps the width it had in Altium.
    fn font(&self, r: &Record) -> TextFont {
        self.entry(r).map(|e| e.1.clone()).unwrap_or_default()
    }

    /// Font `n` of the table (1-based) with its height, as the model stores it on ports, power
    /// ports, sheet symbols and the sheet's system font.
    pub(crate) fn nth(&self, n: i64) -> coppercraft_model::sch::Font {
        let n = if n > 0 { n } else { self.system };
        self.table.get((n - 1) as usize).map(|e| coppercraft_model::sch::Font { size: mil(e.0 as f64 * 10.0), face: e.1.clone() }).unwrap_or_default()
    }

    /// The font record `r` names in field `key` (`FONTID`, or `TEXTFONTID` on sheet entries).
    fn of(&self, r: &Record, key: &str) -> coppercraft_model::sch::Font {
        self.nth(int(r, key))
    }
}

fn justify(n: i64) -> Justify {
    use Justify::*;
    [BottomLeft, BottomCentre, BottomRight, MiddleLeft, MiddleCentre, MiddleRight, TopLeft, TopCentre, TopRight][n.clamp(0, 8) as usize]
}

/// Altium's colour number (blue in the top byte order, BGR) as `0xRRGGBB`; the same swap turns
/// `0xRRGGBB` back into Altium's.
pub(crate) fn rgb(n: i64) -> u32 {
    ((n & 255) << 16 | (n >> 8 & 255) << 8 | (n >> 16 & 255)) as u32
}

/// The colours and line style a record was drawn with. A drawn object (shape, text, picture) that
/// names no colour is black, as Altium draws it; other objects keep the schematic's own colour
/// unless they name one.
fn style_of(r: &Record, drawn: bool) -> Style {
    Style {
        color: r.get_i64("COLOR").map(rgb).or(drawn.then_some(0)),
        fill: if flag(r, "ISSOLID") { r.get_i64("AREACOLOR").map(rgb) } else { None },
        dash: Dash::from_altium(r.get_i64("LINESTYLEEXT").or_else(|| r.get_i64("LINESTYLE")).unwrap_or(0)),
        hollow: drawn && !flag(r, "ISSOLID"),
    }
}

/// Whether a line record's start or end carries Altium's arrow head (`LINESHAPE=2`).
fn line_ends(r: &Record) -> (bool, bool) {
    (int(r, "STARTLINESHAPE") == 2, int(r, "ENDLINESHAPE") == 2)
}

/// How large the heads of a line record are, 0 when it has no size of its own.
fn head_size(r: &Record) -> u8 {
    int(r, "LINESHAPESIZE").clamp(0, 5) as u8
}

/// A graphic record as a shape in frame `f`, if it is one.
fn shape(r: &Record, f: &Frame, fonts: &Fonts) -> Option<Shape> {
    let w = width(r);
    // Coppercraft fills a solid shape in the line colour and an open one with the light body
    // colour, so a solid shape with a light AREACOLOR (BGR) is the body colour, as Altium draws it.
    let area = int(r, "AREACOLOR");
    let dark = (area & 255) * 299 + (area >> 8 & 255) * 587 + (area >> 16 & 255) * 114 < 128_000;
    let filled = flag(r, "ISSOLID") && dark;
    Some(match r.kind()? {
        T::Line => {
            let (a, b) = (f.p(at(r)), f.p(corner(r)));
            let (start_arrow, end_arrow) = line_ends(r);
            if start_arrow || end_arrow {
                Shape::ArrowLine { points: vec![a, b], width: w, start_arrow, end_arrow, head_size: head_size(r) }
            } else {
                Shape::Line { a, b, width: w }
            }
        }
        T::Polyline => {
            let points: Vec<Point> = vertices(r).into_iter().map(|q| f.p(q)).collect();
            let (start_arrow, end_arrow) = line_ends(r);
            if start_arrow || end_arrow {
                Shape::ArrowLine { points, width: w, start_arrow, end_arrow, head_size: head_size(r) }
            } else {
                Shape::Polyline { points, width: w }
            }
        }
        T::Polygon => Shape::Polygon { points: vertices(r).into_iter().map(|q| f.p(q)).collect(), width: w, filled },
        T::Bezier => Shape::Bezier { points: vertices(r).into_iter().map(|q| f.p(q)).collect(), width: w },
        T::Rectangle => Shape::Rect { a: f.p(at(r)), b: f.p(corner(r)), width: w, filled },
        T::RoundRect => {
            let rad = pt(c(r, "CORNERXRADIUS"), c(r, "CORNERYRADIUS"));
            Shape::RoundRect { a: f.p(at(r)), b: f.p(corner(r)), radius: if f.swaps() { pt(rad.y, rad.x) } else { rad }, width: w, filled }
        }
        T::Arc => {
            let a = Arc::from_angles(at(r), c(r, "RADIUS"), r.get_f64("STARTANGLE").unwrap_or(0.0), r.get_f64("ENDANGLE").unwrap_or(0.0));
            Shape::Arc { arc: Arc { centre: f.p(a.centre), radius: a.radius, start: f.angle(a.start), sweep: if f.0.mirror { -a.sweep } else { a.sweep } }, width: w }
        }
        T::EllipticalArc => {
            let (rx, ry) = (c(r, "RADIUS"), c(r, "SECONDARYRADIUS"));
            let a = Arc::from_angles(at(r), rx, r.get_f64("STARTANGLE").unwrap_or(0.0), r.get_f64("ENDANGLE").unwrap_or(0.0));
            let steps = 24;
            let points = (0..=steps)
                .map(|k| {
                    let t = (a.start + a.sweep * k as f64 / steps as f64).to_radians();
                    f.p(a.centre + pt((rx as f64 * t.cos()).round() as i64, (ry as f64 * t.sin()).round() as i64))
                })
                .collect();
            Shape::Polyline { points, width: w }
        }
        T::Ellipse => {
            let (rx, ry) = (c(r, "RADIUS"), r.coord("SECONDARYRADIUS").map(mil_e5_to_nm).unwrap_or(c(r, "RADIUS")));
            Shape::Ellipse { centre: f.p(at(r)), radius: if f.swaps() { pt(ry, rx) } else { pt(rx, ry) }, width: w, filled }
        }
        T::Label => Shape::Text(Text { at: f.p(at(r)), text: text(r, "TEXT"), size: fonts.size(r), angle: f.text_angle(int(r, "ORIENTATION") as f64 * 90.0), justify: justify(int(r, "JUSTIFICATION")), font: fonts.font(r) }),
        _ => return None,
    })
}

fn pin_type(n: i64) -> PinType {
    use PinType::*;
    [Input, Io, Output, OpenCollector, Passive, HiZ, OpenEmitter, Power].get(n as usize).copied().unwrap_or(Passive)
}

fn port_io(n: i64) -> PortIo {
    [PortIo::Unspecified, PortIo::Output, PortIo::Input, PortIo::Bidirectional].get(n as usize).copied().unwrap_or_default()
}

fn power_style(n: i64) -> PowerStyle {
    PowerStyle::ALL.get(n as usize).copied().unwrap_or_default()
}

/// Sheet sizes by `SHEETSTYLE`, in Altium's 10 mil units.
const SHEETS: [(i64, i64); 18] = [
    (1150, 760), (1550, 1110), (2230, 1570), (3150, 2230), (4460, 3150), (950, 750), (1500, 950), (2000, 1500), (3200, 2000),
    (4200, 3200), (1100, 850), (1400, 850), (1700, 1100), (990, 790), (1540, 990), (2060, 1560), (3260, 2060), (4280, 3280),
];

/// The sheet template: Altium's standard title block is our Standard; without it (Altium
/// leaves out a flag that is off) just Altium's border, or plain paper when BORDERON is off too, as
/// the sheet's own template graphics are imported as items.
fn template(head: Option<&Record>) -> String {
    let Some(h) = head else { return "Edge Border".into() };
    let on = |k| h.get_bool(k) == Some(true);
    if on("TITLEBLOCKON") {
        "Standard".into()
    } else if on("BORDERON") {
        "Edge Border".into()
    } else {
        "None".into()
    }
}

/// The sheet size, Altium's own: a standard sheet by `SHEETSTYLE` (turned to portrait by
/// WORKSPACEORIENTATION=1) or the custom width and height, so the sheet's template graphics land
/// on its border as they do in Altium.
fn sheet_size(head: Option<&Record>) -> Point {
    let Some(h) = head else { return pt(mil(11_500.0), mil(7_600.0)) };
    if flag(h, "USECUSTOMSHEET") {
        return pt(c(h, "CUSTOMX"), c(h, "CUSTOMY"));
    }
    let (w, ht) = SHEETS.get(int(h, "SHEETSTYLE").max(0) as usize).copied().unwrap_or(SHEETS[0]);
    let (w, ht) = if int(h, "WORKSPACEORIENTATION") == 1 { (ht, w) } else { (w, ht) };
    pt(mil(w as f64 * 10.0), mil(ht as f64 * 10.0))
}

/// The `SHEETSTYLE` whose paper is exactly `size`, and whether it is turned to portrait.
pub(crate) fn sheet_style(size: Point) -> Option<(i64, bool)> {
    let is = |w: i64, h: i64| size == pt(mil(w as f64 * 10.0), mil(h as f64 * 10.0));
    SHEETS.iter().enumerate().find_map(|(k, &(w, h))| if is(w, h) { Some((k as i64, false)) } else if is(h, w) { Some((k as i64, true)) } else { None })
}

/// Whether `r` is a parameter of the sheet itself: owned by the sheet's record, or by none.
fn is_sheet_param(objs: &[Record], r: &Record) -> bool {
    r.kind() == Some(T::Parameter) && r.owner_index().is_none_or(|o| objs.get(o).and_then(Record::kind) == Some(T::Sheet))
}

/// The objects [`sheet`] reads a sheet's `params` from, in the same order.
pub(crate) fn sheet_params(objs: &[Record]) -> Vec<usize> {
    objs.iter().enumerate().filter(|(_, r)| is_sheet_param(objs, r)).map(|(i, _)| i).collect()
}

/// A custom sheet's zone counts and margin width (Altium's X and Y Region Count and Margin
/// Width, the latter in 10 mil units); a standard sheet keeps its template's. The paper's colour,
/// and a title block without a border, are any sheet's.
fn sheet_frame(head: Option<&Record>) -> coppercraft_model::sch::SheetFrame {
    let Some(h) = head else { return Default::default() };
    let on = |k| h.get_bool(k) == Some(true);
    let any = coppercraft_model::sch::SheetFrame { sheet_color: own_colour(h, "AREACOLOR", PAPER_COLOR), hide_border: on("TITLEBLOCKON") && !on("BORDERON"), ..Default::default() };
    if !flag(h, "USECUSTOMSHEET") {
        return any;
    }
    coppercraft_model::sch::SheetFrame {
        x_zones: int(h, "CUSTOMXZONES").clamp(0, 99) as u32,
        y_zones: int(h, "CUSTOMYZONES").clamp(0, 99) as u32,
        margin: mil(int(h, "CUSTOMMARGINWIDTH").max(0) as f64 * 10.0),
        ..any
    }
}

/// Altium's usual paper, the cream [`coppercraft_model::frame::PAPER`].
pub(crate) const PAPER_COLOR: i64 = 16_317_695;

/// Bumped when the importer starts keeping something write-back would otherwise remove or move
/// (1: a sheet's pictures, `=CurrentDate` and `=CurrentTime`; a board's courtyards on Mechanical
/// 15 and 16, which change places when a part is on the bottom; 2: see [`LOOKS_REV`]; 3: see [`NAMES_REV`];
/// 4: see [`PAPER_REV`]; 5: see [`POINTS_REV`]; 6: see [`TEMPLATE_REV`]); 7 is taken by another
/// branch; 8: see [`SPECIAL_REV`]).
pub(crate) const IMPORT_REV: u32 = SPECIAL_REV;
/// The [`IMPORT_REV`] from which special strings such as `=Title` and `=ProjectName` stay as typed
/// in free texts and in a part's own texts. 7 is taken by another branch.
pub const SPECIAL_REV: u32 = 8;
/// The [`IMPORT_REV`] from which a sheet's template lies under what was drawn on the sheet, as in
/// the file, and not over it.
pub(crate) const TEMPLATE_REV: u32 = POINTS_REV + 1;
/// The [`IMPORT_REV`] from which the points of a wire after the 50th, and those at an x
/// or y of 0, are read.
pub(crate) const POINTS_REV: u32 = PAPER_REV + 1;
/// The [`IMPORT_REV`] from which the paper's colour, and a title block without a border, are read.
pub(crate) const PAPER_REV: u32 = NAMES_REV + 1;
/// The [`IMPORT_REV`] from which a second document of the same name keeps its folder in `file`.
pub(crate) const NAMES_REV: u32 = 3;
/// The [`IMPORT_REV`] from which a net label's justification, a port's fill and name colour, a
/// text frame's underline, and whether a note is collapsed are read, and a note's box colours are
/// in its frame style. An older sheet still writes back: see `writeback::older`.
pub(crate) const LOOKS_REV: u32 = 2;

/// Altium's special strings: a text that is `=Name` shows the sheet's parameter Name, else the
/// project's (names in any case), or `*` when there is none, as Altium does.
fn special(t: &str, sheet: &[Param], project: &[Param], file: &str, project_name: &str) -> String {
    let Some(name) = t.strip_prefix('=').filter(|n| !n.is_empty() && !n.contains(' ')) else { return t.to_string() };
    // Altium stores `*` for a field it fills in when it prints (document and project names), so that is not an answer.
    let find = |ps: &[Param]| ps.iter().find(|p| p.name.eq_ignore_ascii_case(name) && p.value != "*").map(|p| p.value.clone());
    find(sheet)
        .or_else(|| find(project))
        .or_else(|| name.eq_ignore_ascii_case("DocumentName").then(|| file.to_string()))
        .or_else(|| name.eq_ignore_ascii_case("ProjectName").then(|| project_name.to_string()))
        // Altium fills the date and time in when it prints, so they stay a special string to resolve then.
        .unwrap_or_else(|| if coppercraft_model::params::live(name).is_some() { t.to_string() } else { "*".into() })
}

/// Give `was`, a sheet imported before [`SPECIAL_REV`], the special strings that `fresh` has where
/// `was` holds exactly the words the older import made of them: no edit made here. A text that is
/// anything else stays the change somebody made.
pub fn sheet_specials(was: &mut Sheet, fresh: &Sheet, project: &Project) {
    let pname = if project.name.is_empty() { String::new() } else { format!("{}.PrjPcb", project.name) };
    let file = fresh.file.as_str();
    let items: HashMap<(&str, u32), &Item> = fresh.items.iter().filter_map(|i| Some(((i.origin.as_ref()?.stream.as_str(), i.origin.as_ref()?.index), &**i))).collect();
    for it in &mut was.items {
        let Some(f) = it.origin.as_ref().and_then(|o| items.get(&(o.stream.as_str(), o.index))).copied() else { continue };
        match (&mut it.kind, &f.kind) {
            (Kind::Text(a), Kind::Text(b)) => {
                if a.text == special(&b.text, &fresh.params, &project.params, file, &pname) {
                    a.text.clone_from(&b.text);
                }
            }
            (Kind::Shape(Shape::Text(a)), Kind::Shape(Shape::Text(b))) if a.text == special(&b.text, &fresh.params, &project.params, file, &pname) => a.text.clone_from(&b.text),
            (Kind::Component(a), Kind::Component(b)) => {
                let sheet: Vec<Param> = b.params.iter().chain(&fresh.params).cloned().collect();
                for (x, y) in a.symbol.shapes.iter_mut().zip(&b.symbol.shapes) {
                    if let (Shape::Text(t), Shape::Text(u)) = (x, y) && t.text == special(&u.text, &sheet, &project.params, file, &pname) {
                        t.text.clone_from(&u.text);
                    }
                }
            }
            _ => {}
        }
    }
}

/// A text frame or note as text hanging from its top left corner.
fn text_frame(r: &Record, fonts: &Fonts) -> Text {
    let (a, b) = (at(r), corner(r));
    Text { at: pt(a.x.min(b.x), a.y.max(b.y)), text: text(r, "TEXT").replace("~1", "\n"), size: fonts.size(r), angle: 0.0, justify: Justify::TopLeft, font: fonts.font(r) }
}

/// The colour a record names under `key`, unless it is the `usual` one.
fn own_colour(r: &Record, key: &str, usual: i64) -> Option<u32> {
    r.get_i64(key).filter(|&n| n != usual).map(rgb)
}

/// A port's border and fill. Altium fills every port, and writes no ISSOLID on one.
pub(crate) fn port_style(r: &Record) -> Style {
    Style { fill: own_colour(r, "AREACOLOR", crate::writeback::PORT_FILL), ..style_of(r, false) }
}

fn regular_port(r: &Record, fonts: &Fonts) -> Port {
    Port {
        at: at(r),
        name: text(r, "NAME"),
        io: port_io(int(r, "IOTYPE")),
        width: c(r, "WIDTH"),
        height: c(r, "HEIGHT"),
        vertical: (4..=7).contains(&int(r, "STYLE")),
        font: fonts.nth(r.get_i64("TEXTFONTID").or_else(|| r.get_i64("FONTID")).unwrap_or(0)),
        style: [PortStyle::None, PortStyle::Left, PortStyle::Right, PortStyle::LeftRight][(int(r, "STYLE").rem_euclid(4)) as usize],
        align: PortAlign::from_code(int(r, "ALIGNMENT")),
        text_color: own_colour(r, "TEXTCOLOR", crate::writeback::PORT_LINE),
    }
}

pub fn sheet(project: &mut Project, d: &SchDoc, file: &str, warnings: &mut Vec<String>) -> Sheet {
    let objs = d.objects();
    let mut children: Vec<Vec<usize>> = vec![vec![]; objs.len()];
    for (i, r) in objs.iter().enumerate() {
        if let Some(o) = r.owner_index().filter(|&o| o < objs.len()) {
            children[o].push(i);
        }
    }
    let head = objs.iter().find(|r| r.kind() == Some(T::Sheet));
    let fonts = fonts(head);
    let size = sheet_size(head);
    let name = crate::base_name(file).trim_end_matches(".SchDoc").trim_end_matches(".schdoc").to_string();
    let system_font = fonts.nth(0);
    let mut sh = Sheet { id: id(project), name, file: file.into(), size, items: vec![], params: vec![], template: template(head), system_font, frame: sheet_frame(head), port_xrefs: false, imported: IMPORT_REV, guides: vec![], device_items: Default::default(), display_unit: head.and_then(|h| h.get_i64("DISPLAY_UNIT")).and_then(|u| u.try_into().ok()) };
    let mut skipped = 0;
    let mut masks_off = 0;
    let mut linked = 0;
    let pictures = d.compound.stream("/Storage").map(pictures::storage).unwrap_or_default();
    for (i, r) in objs.iter().enumerate() {
        // Children are read with their parents.
        if r.owner_index().is_some() {
            if is_sheet_param(objs, r) {
                sh.params.push(Param { name: text(r, "NAME"), value: text(r, "TEXT") });
            }
            continue;
        }
        let kind = match r.kind() {
            Some(T::Component) => {
                Kind::Component(component(objs, &children, i, &fonts, None))
            }
            Some(T::Wire) => Kind::Wire { points: vertices(r), style: line_style(r, WIRE_WIDTH) },
            Some(T::Bus) => Kind::Bus { points: vertices(r), style: line_style(r, BUS_WIDTH) },
            Some(T::BusEntry) => Kind::BusEntry { a: at(r), b: corner(r) },
            Some(T::Junction) => Kind::Junction { at: at(r) },
            Some(T::NoErc) => Kind::NoErc { at: at(r), violation: None },
            Some(T::NetLabel) => Kind::NetLabel(Label { at: at(r), text: text(r, "TEXT"), angle: int(r, "ORIENTATION") as f64 * 90.0, size: fonts.size(r), justify: justify(int(r, "JUSTIFICATION")), font: fonts.font(r) }),
            Some(T::PowerPort) => Kind::PowerPort(PowerPort {
                at: at(r),
                net: text(r, "TEXT"),
                style: power_style(int(r, "STYLE")),
                angle: int(r, "ORIENTATION") as f64 * 90.0,
                show_net: r.get_bool("SHOWNETNAME").unwrap_or(true),
                label: Default::default(),
                font: fonts.of(r, "FONTID"),
            }),
            Some(T::Port) => Kind::Port(regular_port(r, &fonts)),
            Some(T::SheetSymbol) => {
                let kids = &children[i];
                let child = |t: T| kids.iter().map(|&k| &objs[k]).find(|k| k.kind() == Some(t));
                let child_text = |t: T| child(t).map(|k| text(k, "TEXT")).unwrap_or_default();
                let child_font = |t: T| child(t).map(|k| fonts.of(k, "FONTID")).unwrap_or_default();
                let entries = kids
                    .iter()
                    .map(|&k| &objs[k])
                    .filter(|k| k.kind() == Some(T::SheetEntry))
                    .map(|e| SheetEntry {
                        name: text(e, "NAME"),
                        side: [Side::Left, Side::Right, Side::Top, Side::Bottom][int(e, "SIDE").clamp(0, 3) as usize],
                        // DISTANCEFROMTOP counts 100 mil steps; FRAC1 is a millionth of a step
                        // (500000 puts an entry on the 50 mil half step).
                        offset: mil(int(e, "DISTANCEFROMTOP") as f64 * 100.0) + int(e, "DISTANCEFROMTOP_FRAC1") * 254 / 100,
                        io: port_io(int(e, "IOTYPE")),
                        font: fonts.of(e, "TEXTFONTID"),
                    })
                    .collect();
                Kind::SheetSymbol(SheetSymbol { at: at(r), size: pt(c(r, "XSIZE"), c(r, "YSIZE")), name: child_text(T::SheetName), file: child_text(T::FileName), entries, name_font: child_font(T::SheetName), file_font: child_font(T::FileName) })
            }
            Some(T::Label) => Kind::Text(Text { at: at(r), text: text(r, "TEXT"), size: fonts.size(r), angle: int(r, "ORIENTATION") as f64 * 90.0, justify: justify(int(r, "JUSTIFICATION")), font: fonts.font(r) }),
            // A text frame keeps its box (border, fill), a note its yellow paper, folded corner and author.
            Some(f @ (T::TextFrame | T::Note)) => {
                let note = f == T::Note;
                Kind::TextFrame(coppercraft_model::sch::TextFrame {
                    a: at(r),
                    b: corner(r),
                    text: text(r, "TEXT").replace("~1", "\n"),
                    size: fonts.size(r),
                    border: flag(r, "SHOWBORDER"),
                    fill: flag(r, "ISSOLID"),
                    note,
                    author: if note { text(r, "AUTHOR") } else { String::new() },
                    font: fonts.font(r),
                    color: Some(rgb(int(r, "TEXTCOLOR"))),
                    style: coppercraft_model::sch::FrameStyle { align: frame_align(int(r, "ALIGNMENT")), underline: fonts.underlined(r), collapsed: note && flag(r, "COLLAPSED"), ..Default::default() },
                })
            }
            Some(T::Parameter) => {
                sh.params.push(Param { name: text(r, "NAME"), value: text(r, "TEXT") });
                continue;
            }
            // Record 43 is the Parameter Set directive, its parameters are children.
            Some(T::WarningSign) => Kind::ParameterSet(ParameterSet {
                at: at(r),
                angle: int(r, "ORIENTATION") as f64 * 90.0,
                name: text(r, "NAME"),
                params: children[i].iter().map(|&k| &objs[k]).filter(|k| k.kind() == Some(T::Parameter)).map(|k| Param { name: text(k, "NAME"), value: text(k, "TEXT") }).collect(),
                hidden: children[i].iter().map(|&k| &objs[k]).filter(|k| k.kind() == Some(T::Parameter) && flag(k, "ISHIDDEN")).map(|k| text(k, "NAME")).collect(),
                ..Default::default()
            }),
            // A collapsed mask is switched off in Altium, so it hides nothing.
            Some(T::CompileMask) if flag(r, "COLLAPSED") => {
                masks_off += 1;
                continue;
            }
            Some(T::CompileMask) => Kind::CompileMask { a: at(r), b: corner(r) },
            Some(T::Blanket) => Kind::Blanket(Blanket { points: vertices(r), ..Default::default() }),
            // The sheet's template (its own border and title block) is graphics owned by this record,
            // which is the first of a sheet, so they lie under what was drawn on it.
            Some(T::Template) => {
                for &k in &children[i] {
                    let r = &objs[k];
                    let kind = match (r.kind(), shape(r, &Frame::SHEET, &fonts)) {
                        (Some(T::Image), _) => {
                            let png = if flag(r, "EMBEDIMAGE") { pictures::find(&pictures, &text(r, "FILENAME")).and_then(pictures::to_png) } else { None };
                            let Some(png) = png else {
                                linked += 1;
                                continue;
                            };
                            Kind::Image(coppercraft_model::sch::Image { a: at(r), b: corner(r), hash: project.add_image(png), keep_aspect: flag(r, "KEEPASPECT"), border: flag(r, "BORDERON") })
                        }
                        (Some(T::TextFrame | T::Note), _) => Kind::Text(text_frame(r, &fonts)),
                        (_, Some(s)) => Kind::Shape(s),
                        _ => {
                            skipped += 1;
                            continue;
                        }
                    };
                    let mut style = style_of(r, matches!(kind, Kind::Shape(_) | Kind::Text(_)));
                    if let Some(n) = r.get_i64("TEXTCOLOR") {
                        style.color = Some(rgb(n));
                    }
                    sh.items.push(Item { id: id(project), origin: origin(file, "FileHeader", k), style, kind }.into());
                }
                continue;
            }
            Some(T::Sheet | T::Designator | T::HarnessConnector | T::SignalHarness) => continue,
            Some(T::Image) => {
                let png = if flag(r, "EMBEDIMAGE") { pictures::find(&pictures, &text(r, "FILENAME")).and_then(pictures::to_png) } else { None };
                let Some(png) = png else {
                    linked += 1;
                    continue;
                };
                Kind::Image(coppercraft_model::sch::Image { a: at(r), b: corner(r), hash: project.add_image(png), keep_aspect: flag(r, "KEEPASPECT"), border: flag(r, "BORDERON") })
            }
            _ => match shape(r, &Frame::SHEET, &fonts) {
                Some(s) => Kind::Shape(s),
                None => {
                    skipped += 1;
                    continue;
                }
            },
        };
        let mut style = if matches!(kind, Kind::Component(_)) { Style::default() } else { style_of(r, matches!(kind, Kind::Shape(_) | Kind::Text(_) | Kind::TextFrame(_) | Kind::Image(_))) };
        // A junction Altium placed itself is drawn in its preference colour, whatever it stores.
        if matches!(kind, Kind::Junction { .. }) && int(r, "INDEXINSHEET") == -1 {
            style.color = None;
        }
        let mut kind = kind;
        match &mut kind {
            Kind::Port(_) => style = port_style(r),
            // A wire's colour is part of its own line style, so that editing it shows.
            Kind::Wire { .. } | Kind::Bus { .. } => style.color = None,
            // So are a text frame's and a note's box colours.
            Kind::TextFrame(f) => {
                (f.style.border_color, f.style.fill_color) = (style.color.take(), style.fill.take());
            }
            _ => {}
        }
        sh.items.push(Item { id: id(project), origin: origin(file, "FileHeader", i), style, kind }.into());
    }
    // Newer files keep their blankets in /Additional.
    for (i, r) in d.additional.iter().flat_map(|a| a.records.iter().skip(1).enumerate()).filter(|(_, r)| r.kind() == Some(T::Blanket)) {
        let style = style_of(r, false);
        sh.items.push(Item { id: id(project), origin: origin(file, "Additional", i), style, kind: Kind::Blanket(Blanket { points: vertices(r), ..Default::default() }) }.into());
    }
    attach_to_blankets(&mut sh.items);
    let pname = if project.name.is_empty() { String::new() } else { format!("{}.PrjPcb", project.name) };
    // Special strings (=Title) stay as typed, so a new file has them again; a parameter that
    // names another part parameter, or one of the sheet or project, keeps its value.
    for it in &mut sh.items {
        if let Kind::Component(c) = &mut it.kind {
            let own: Vec<Param> = c.params.clone();
            for p in &mut c.params {
                let named = p.value.strip_prefix('=').map(str::trim).unwrap_or("");
                if !named.is_empty() && coppercraft_model::param(&own, named).is_none() && !coppercraft_model::params::BUILT_IN.iter().any(|b| b.eq_ignore_ascii_case(named)) {
                    p.value = special(&p.value, &sh.params, &project.params, file, &pname);
                }
            }
        }
    }
    // Harness objects live in /FileHeader in old files and in /Additional in new ones.
    let extra = d.additional.as_ref().map(|a| a.records.get(1..).unwrap_or(&[])).unwrap_or(&[]);
    for (n, recs) in [objs, extra].into_iter().enumerate() {
        for (i, kind, ty) in harnesses(recs) {
            if let Some((name, signals)) = ty
                && !project.harness_types.iter().any(|t| t.name == name)
            {
                project.harness_types.push(HarnessType { name, signals });
            }
            let color = matches!(kind, Kind::SignalHarness { .. }).then(|| own_colour(&recs[i], "COLOR", crate::writeback::HARNESS_LINE)).flatten();
            sh.items.push(Item { id: id(project), origin: origin(file, if n == 0 { "FileHeader" } else { "Additional" }, i), style: Style { color, ..Default::default() }, kind }.into());
        }
    }
    if skipped > 0 {
        warnings.push(format!("{file}: {skipped} objects of kinds CopperCraft does not draw yet were left out"));
    }
    warnings.extend(mask_warnings(file, &sh, masks_off));
    if linked > 0 {
        warnings.push(format!("{file}: {linked} images linked to a file on disk, or in a format CopperCraft cannot read (it reads embedded PNG, BMP and JPEG), were left out"));
    }
    sh
}

/// The objects of a SchDoc that are the graphics of its template.
pub(crate) fn of_template(objs: &[Record]) -> BTreeSet<u32> {
    let owner = |r: &Record| r.owner_index().and_then(|o| objs.get(o)).and_then(Record::kind);
    objs.iter().enumerate().filter(|(_, r)| owner(r) == Some(T::Template)).map(|(i, _)| i as u32).collect()
}

/// Whether `i` was read after all that is drawn on the sheet itself, whatever its place in the file.
pub(crate) fn read_last(i: &Item) -> bool {
    matches!(i.kind, Kind::HarnessConnector(_) | Kind::SignalHarness { .. }) || i.origin.as_ref().is_some_and(|o| o.stream != "FileHeader")
}

/// Put the graphics of the template, the objects `template`, of a sheet from before [`TEMPLATE_REV`]
/// under what was drawn on it. Not when something was sent to the other side of them since.
pub(crate) fn template_under(s: &mut Sheet, template: &BTreeSet<u32>) {
    let index = |i: &Item| i.origin.as_ref().filter(|o| o.stream == "FileHeader").map(|o| o.index);
    let of = |i: &Item| index(i).is_some_and(|k| template.contains(&k));
    let Some(first) = s.items.iter().position(|i| of(i)) else { return };
    let (low, top) = s.items.split_at(first);
    let as_read = low.iter().all(|i| i.origin.is_some() && !read_last(i)) && top.iter().all(|i| of(i) || i.origin.is_none() || read_last(i));
    let graphics: Vec<_> = top.iter().filter(|i| of(i)).cloned().collect();
    if !as_read || !graphics.is_sorted_by_key(|i| index(i)) {
        return;
    }
    let at = low.iter().position(|i| index(i) > index(&graphics[0])).unwrap_or(first);
    s.items.retain(|i| !of(i));
    s.items.splice(at..at, graphics);
}

/// What the user should know of the compile masks (record 211): no real Altium file with one was
/// found to check the record against, so what they leave out is worth a look.
fn mask_warnings(file: &str, sh: &Sheet, off: usize) -> Vec<String> {
    let on = sh.items.iter().filter(|i| matches!(i.kind, Kind::CompileMask { .. })).count();
    let mut out = vec![];
    if on > 0 {
        let mut parts: Vec<String> = coppercraft_model::sch::masked(sh).iter().filter_map(|id| sh.items.iter().find(|i| i.id == *id)).filter_map(|i| if let Kind::Component(c) = &i.kind { Some(c.designator.clone()) } else { None }).collect();
        parts.sort();
        let parts = if parts.is_empty() { "no parts".into() } else { parts.join(", ") };
        out.push(format!("{file}: {on} compile masks leave {parts} out of the netlist and the board. Check that against Altium: this part of the file format has not been checked against a real design yet"));
    }
    if off > 0 {
        out.push(format!("{file}: {off} collapsed compile masks are switched off in Altium, so they were left out and what is under them stays in the design"));
    }
    out
}

/// The parts whose record gives a type number that is not a known one: they are read as Standard.
pub(crate) fn special_types(d: &SchDoc, sh: &Sheet) -> Vec<String> {
    let objs = d.objects();
    sh.items.iter().filter_map(|it| {
        let Kind::Component(c) = &it.kind else { return None };
        let r = objs.get(it.origin.as_ref()?.index as usize)?;
        crate::part_type::read(|k| r.get_i64(k)).is_err().then(|| c.designator.clone())
    }).collect()
}

/// The Altium unique id of each sheet symbol on `sh`, which starts the ids of the board parts under it.
pub(crate) fn symbol_ids(d: &SchDoc, sh: &Sheet) -> Vec<(coppercraft_model::Id, String)> {
    let objs = d.objects();
    sh.items.iter().filter(|it| matches!(it.kind, Kind::SheetSymbol(_))).filter_map(|it| Some((it.id, text(objs.get(it.origin.as_ref()?.index as usize)?, "UNIQUEID")))).collect()
}

/// Altium gives a blanket its parameters through a Parameter Set directive touching its edge:
/// the first such directive becomes the blanket's name and parameters.
fn attach_to_blankets(items: &mut Vec<coppercraft_model::Shared<Item>>) {
    let on_edge = |pts: &[Point], p: Point| {
        let n = pts.len();
        (0..n).any(|k| {
            let (a, b) = (pts[k], pts[(k + 1) % n]);
            let cross = (b.x - a.x) as i128 * (p.y - a.y) as i128 - (b.y - a.y) as i128 * (p.x - a.x) as i128;
            let len = (((b.x - a.x) as f64).powi(2) + ((b.y - a.y) as f64).powi(2)).sqrt().max(1.0);
            // Within 1 mil of the edge, to absorb Altium's unit rounding.
            (cross as f64 / len).abs() <= 25_400.0 && p.x >= a.x.min(b.x) - 25_400 && p.x <= a.x.max(b.x) + 25_400 && p.y >= a.y.min(b.y) - 25_400 && p.y <= a.y.max(b.y) + 25_400
        })
    };
    let mut taken = vec![];
    for bi in 0..items.len() {
        let Kind::Blanket(b) = &items[bi].kind else { continue };
        let pts = b.points.clone();
        let Some(si) = (0..items.len()).find(|&k| !taken.contains(&k) && matches!(&items[k].kind, Kind::ParameterSet(p) if on_edge(&pts, p.at))) else { continue };
        let Kind::ParameterSet(p) = items[si].kind.clone() else { continue };
        if let Kind::Blanket(b) = &mut items[bi].kind {
            b.name = p.name;
            b.params = p.params;
            b.tag = Some((p.at, p.angle));
            b.hidden = p.hidden;
        }
        taken.push(si);
    }
    let mut k = 0;
    items.retain(|_| {
        k += 1;
        !taken.contains(&(k - 1))
    });
}

/// The LINEWIDTH a new signal harness has (Medium).
pub(crate) const HARNESS_WIDTH: i64 = 2;

/// A signal harness's line width, recorded unless it is the usual one.
fn harness_width(r: &Record) -> Option<coppercraft_model::sch::LineWidth> {
    let w = int(r, "LINEWIDTH").clamp(0, 3);
    (w != HARNESS_WIDTH).then(|| coppercraft_model::sch::LineWidth::ALL[w as usize])
}

/// The harness connectors (215, with entries 216 and a type name 217 below them) and signal
/// harnesses (218, with an optional name in a 217 below) among `objs`, as (record index, item,
/// and for connectors the harness type with its signals). An entry or type with no OWNERINDEX
/// belongs to record 0 (Altium leaves out zero values).
fn harnesses(objs: &[Record]) -> Vec<(usize, Kind, Option<(String, Vec<String>)>)> {
    let kids = |i: usize, t: T| objs.iter().filter(move |r| r.owner_index().unwrap_or(0) == i && r.kind() == Some(t));
    let mut out = vec![];
    for (i, r) in objs.iter().enumerate() {
        match r.kind() {
            Some(T::HarnessConnector) => {
                // HARNESSCONNECTORSIDE is the edge the harness leaves from; entries sit on the opposite one.
                let side = [Side::Left, Side::Right, Side::Top, Side::Bottom][int(r, "HARNESSCONNECTORSIDE").clamp(0, 3) as usize];
                // Entry offsets count in 100 mil steps plus a millionth-step fraction.
                let entries: Vec<HarnessEntry> = kids(i, T::HarnessEntry)
                    .map(|e| HarnessEntry { name: text(e, "NAME"), offset: mil(int(e, "DISTANCEFROMTOP") as f64 * 100.0) + int(e, "DISTANCEFROMTOP_FRAC1") * 254 / 100 })
                    .collect();
                let type_name = kids(i, T::HarnessType).map(|k| text(k, "TEXT")).next().unwrap_or_default();
                let signals = entries.iter().map(|e| e.name.clone()).collect();
                let size = pt(c(r, "XSIZE"), c(r, "YSIZE"));
                out.push((i, Kind::HarnessConnector(HarnessConnector { at: at(r), size, type_name: type_name.clone(), side, entries, exit: Some(c(r, "PRIMARYCONNECTIONPOSITION")) }), Some((type_name, signals))));
            }
            Some(T::SignalHarness) => {
                let name = kids(i, T::HarnessType).map(|k| text(k, "TEXT")).next().unwrap_or_default();
                out.push((i, Kind::SignalHarness { points: vertices(r), name, width: harness_width(r) }, None));
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(s: &str) -> Record {
        Record::from_payload(0, format!("{s}\0").into_bytes())
    }

    #[test]
    fn a_font_table_is_as_long_as_its_record_not_as_its_count() {
        let f = fonts(Some(&rec("|RECORD=31|FONTIDCOUNT=300000|SIZE1=10|FONTNAME1=Arial")));
        assert!((1..10).contains(&f.table.len()) && f.underlined.len() < 10, "{}", f.table.len());
    }

    #[test]
    fn text_keeps_its_altium_font() {
        let f = fonts(Some(&rec("|RECORD=31|FONTIDCOUNT=3|SIZE1=10|FONTNAME1=Times New Roman|SIZE2=8|FONTNAME2=Arial|BOLD2=T|SIZE3=9|FONTNAME3=Courier New|ITALIC3=T|")));
        let tt = |family: &str, bold, italic| TextFont::TrueType { family: family.into(), bold, italic };
        assert_eq!(f.font(&rec("|RECORD=4|FONTID=2|")), tt("Arial", true, false));
        assert_eq!(f.font(&rec("|RECORD=4|FONTID=3|")), tt("JetBrains Mono", false, true));
        assert_eq!((f.font(&rec("|RECORD=4|")), f.size(&rec("|RECORD=4|"))), (tt("Times New Roman", false, false), mil(100.0)));
        assert_eq!(fonts(None).font(&rec("|RECORD=4|")), TextFont::Stroke, "no font table: the schematic default");
    }

    /// Ports, power ports, sheet symbols and entries keep the font their record names, and pins
    /// the sheet's system font; with no font table they keep the default look.
    #[test]
    fn port_and_pin_fonts_come_from_the_table() {
        let f = fonts(Some(&rec("|RECORD=31|FONTIDCOUNT=2|SIZE1=10|FONTNAME1=Times New Roman|SIZE2=8|FONTNAME2=Arial|BOLD2=T|")));
        let tt = |family: &str, bold| TextFont::TrueType { family: family.into(), bold, italic: false };
        assert_eq!(f.of(&rec("|RECORD=18|FONTID=2|"), "FONTID"), Font { size: mil(80.0), face: tt("Arial", true) });
        assert_eq!(f.of(&rec("|RECORD=16|TEXTFONTID=1|"), "TEXTFONTID"), Font { size: mil(100.0), face: f.nth(1).face.clone() });
        assert_eq!(f.of(&rec("|RECORD=17|"), "FONTID"), f.nth(1), "no FONTID: font 1, as Altium");
        assert!(fonts(None).of(&rec("|RECORD=18|FONTID=2|"), "FONTID").is_default());
    }

    #[test]
    fn imported_ports_keep_explicit_fonts_and_inherit_the_sheet_system_font() {
        use coppercraft_altium::{ole::{Compound, Stream}, sch::RecordStream};

        let records = vec![
            rec("|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|"),
            rec("|RECORD=31|FONTIDCOUNT=2|SIZE1=10|FONTNAME1=Arial|SIZE2=8|FONTNAME2=Courier New|ITALIC2=T|SYSTEMFONT=2|"),
            rec("|RECORD=18|NAME=Named|TEXTFONTID=1|FONTID=2|"),
            rec("|RECORD=18|NAME=Legacy|FONTID=1|"),
            rec("|RECORD=18|NAME=Default|TEXTFONTID=0|"),
            rec("|RECORD=17|TEXT=VCC|"),
        ];
        let stream = RecordStream { records, trailing: vec![] }.encode().unwrap();
        let doc = SchDoc::from_compound(Compound {
            streams: vec![Stream { path: "/FileHeader".into(), data: stream }],
            ..Compound::default()
        }).unwrap();
        let sheet = sheet(&mut Project::new("Test"), &doc, "Main.SchDoc", &mut vec![]);
        assert_eq!(sheet.system_font.size, mil(80.0));
        let ports: Vec<_> = sheet.items.iter().filter_map(|item| match &item.kind {
            Kind::Port(port) => Some((port.name.as_str(), &port.font)),
            _ => None,
        }).collect();
        let sans = Font { size: mil(100.0), face: TextFont::TrueType { family: "Arial".into(), bold: false, italic: false } };
        assert_eq!(ports, [("Named", &sans), ("Legacy", &sans), ("Default", &sheet.system_font)]);
        let power = sheet.items.iter().find_map(|item| match &item.kind {
            Kind::PowerPort(port) => Some(&port.font),
            _ => None,
        }).unwrap();
        assert_eq!(power, &sheet.system_font);
    }

    #[test]
    fn imported_ports_keep_a_fixed_style_not_automatic() {
        let table = fonts(None);
        for style in 0i64..=7 {
            let port = regular_port(&rec(&format!("|RECORD=18|STYLE={style}|")), &table);
            let want = [PortStyle::None, PortStyle::Left, PortStyle::Right, PortStyle::LeftRight][(style % 4) as usize];
            assert_eq!((port.style, port.vertical, port.style_code()), (want, style >= 4, style), "STYLE {style}");
            assert!(!port.style.is_auto(), "STYLE {style}");
        }
    }

    fn doc_of(records: &[&str]) -> coppercraft_altium::sch::SchDoc {
        use coppercraft_altium::{ole::{Compound, Stream}, sch::{RecordStream, SchDoc}};
        let records = std::iter::once("|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|").chain(records.iter().copied()).map(rec).collect();
        let data = RecordStream { records, trailing: vec![] }.encode().unwrap();
        SchDoc::from_compound(Compound { streams: vec![Stream { path: "/FileHeader".into(), data }], ..Compound::default() }).unwrap()
    }

    /// The nets of a sheet made of `records`, each with its pins, and the import's warnings.
    fn nets_of(records: &[&str]) -> (Vec<(String, Vec<String>)>, Vec<String>) {
        let mut project = Project::new("Test");
        let mut warnings = vec![];
        let sheet = sheet(&mut project, &doc_of(records), "Main.SchDoc", &mut warnings);
        project.sheets.push(sheet.into());
        (coppercraft_connect::netlist(&project).nets.into_iter().map(|n| (n.name, n.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect())).collect(), warnings)
    }

    /// A made-up hidden supply pin whose net is not its name, as Altium stores it: a parameter of
    /// the pin. A visible pin with the same parameter stays where it is.
    #[test]
    fn a_hidden_pin_joins_the_net_it_names_not_its_own_name() {
        let (nets, _) = nets_of(&[
            "|RECORD=31|",
            "|RECORD=1|LOCATION.X=100|LOCATION.Y=100|CURRENTPARTID=1|",
            "|RECORD=34|OWNERINDEX=1|TEXT=U1|NAME=Designator|",
            "|RECORD=2|OWNERINDEX=1|OWNERPARTID=1|LOCATION.X=100|LOCATION.Y=100|PINLENGTH=10|PINCONGLOMERATE=4|NAME=VDD|DESIGNATOR=1|",
            "|RECORD=41|OWNERINDEX=3|OWNERPARTID=-1|COLOR=8388608|FONTID=1|TEXT=+3V3|NAME=HiddenNetName|",
            "|RECORD=2|OWNERINDEX=1|OWNERPARTID=1|LOCATION.X=100|LOCATION.Y=110|PINLENGTH=10|PINCONGLOMERATE=4|NAME=GND|DESIGNATOR=2|",
            "|RECORD=2|OWNERINDEX=1|OWNERPARTID=1|LOCATION.X=100|LOCATION.Y=120|PINLENGTH=10|PINCONGLOMERATE=0|NAME=IN|DESIGNATOR=3|",
            "|RECORD=41|OWNERINDEX=6|OWNERPARTID=-1|TEXT=OTHER|NAME=HiddenNetName|",
        ]);
        let of = |pin: &str| nets.iter().find(|n| n.1.iter().any(|p| p == pin)).map(|n| n.0.as_str());
        assert_eq!((of("U1.1"), of("U1.2")), (Some("+3V3"), Some("GND")), "{nets:?}");
        assert!(nets.iter().all(|n| n.0 != "OTHER" && n.0 != "VDD"), "{nets:?}");
    }

    #[test]
    fn a_compile_mask_keeps_what_it_covers_out_of_the_netlist_unless_collapsed() {
        let nets = |mask: &str| {
            nets_of(&[
                "|RECORD=31|",
                mask,
                "|RECORD=25|LOCATION.X=110|LOCATION.Y=100|TEXT=MASKED|",
                "|RECORD=27|LOCATIONCOUNT=2|X1=100|Y1=100|X2=140|Y2=100|",
                "|RECORD=1|LOCATION.X=100|LOCATION.Y=100|CURRENTPARTID=1|",
                "|RECORD=34|OWNERINDEX=4|TEXT=R1|NAME=Designator|",
                "|RECORD=2|OWNERINDEX=4|OWNERPARTID=1|LOCATION.X=100|LOCATION.Y=100|PINLENGTH=10|NAME=1|DESIGNATOR=1|",
            ])
        };
        let (masked, warned) = nets("|RECORD=211|LOCATION.X=50|LOCATION.Y=50|CORNER.X=200|CORNER.Y=200|");
        assert!(masked.is_empty(), "{masked:?}");
        assert!(warned.iter().any(|w| w.contains("compile masks leave R1 out")), "{warned:?}");
        let (open, warned) = nets("|RECORD=211|LOCATION.X=50|LOCATION.Y=50|CORNER.X=200|CORNER.Y=200|COLLAPSED=T|");
        assert_eq!(open[0].1, ["R1.1"], "{open:?}");
        assert!(warned.iter().any(|w| w.contains("1 collapsed compile masks")), "{warned:?}");
    }

    /// A made-up SPI connector with two entries and a harness leaving it, in Altium's records.
    #[test]
    fn harness_records_become_connectors_and_signal_harnesses() {
        let objs = vec![
            // Field case and the missing OWNERINDEX=0 as Altium writes them in /Additional.
            rec("|RECORD=215|Location.X=100|Location.Y=200|XSize=60|YSize=40|PrimaryConnectionPosition=20|HarnessConnectorSide=1|"),
            rec("|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop=1|Name=SCK|"),
            rec("|RECORD=216|OwnerIndexAdditionalList=T|DistanceFromTop=1|DistanceFromTop_Frac1=500000|Name=MOSI|"),
            rec("|RECORD=217|OwnerIndexAdditionalList=T|Location.X=100|Location.Y=200|Text=SPI|"),
            rec("|RECORD=218|LOCATIONCOUNT=2|X1=160|Y1=180|X2=220|Y2=180|"),
            rec("|RECORD=217|OWNERINDEX=4|TEXT=SPI0|"),
        ];
        let h = harnesses(&objs);
        assert_eq!(h.len(), 2);
        let Kind::HarnessConnector(c) = &h[0].1 else { panic!("connector") };
        assert_eq!((c.type_name.as_str(), c.side, c.entries.len()), ("SPI", Side::Right, 2));
        // Altium counts coordinates in 10 mil units.
        assert_eq!(c.at, pt(mil(1000.0), mil(2000.0)));
        assert_eq!(c.size, pt(mil(600.0), mil(400.0)));
        assert_eq!((c.entries[1].name.as_str(), c.entries[1].offset), ("MOSI", mil(150.0)));
        assert_eq!(h[0].2, Some(("SPI".to_string(), vec!["SCK".to_string(), "MOSI".to_string()])));
        let Kind::SignalHarness { points, name, width } = &h[1].1 else { panic!("harness") };
        // LINEWIDTH left out is Altium's zero, its smallest line.
        assert_eq!(*width, Some(coppercraft_model::sch::LineWidth::Smallest));
        assert_eq!((points.len(), name.as_str()), (2, "SPI0"));
        assert_eq!(points[1], pt(mil(2200.0), mil(1800.0)));
    }

    #[test]
    fn sheets_keep_altium_sizes_and_only_the_altium_title_block_is_standard() {
        assert_eq!(sheet_size(Some(&rec("|RECORD=31|SHEETSTYLE=0|"))), pt(mil(11_500.0), mil(7_600.0)));
        assert_eq!(sheet_size(Some(&rec("|RECORD=31|SHEETSTYLE=0|WORKSPACEORIENTATION=1|"))), pt(mil(7_600.0), mil(11_500.0)));
        assert_eq!(sheet_size(Some(&rec("|RECORD=31|SHEETSTYLE=11|"))), pt(mil(14_000.0), mil(8_500.0)));
        assert_eq!(sheet_size(Some(&rec("|RECORD=31|USECUSTOMSHEET=T|CUSTOMX=1000|CUSTOMY=800|"))), pt(mil(10_000.0), mil(8_000.0)));
        assert_eq!(template(Some(&rec("|RECORD=31|TITLEBLOCKON=T|"))), "Standard");
        // Altium leaves out a false TITLEBLOCKON.
        assert_eq!(template(Some(&rec("|RECORD=31|BORDERON=T|"))), "Edge Border");
        assert_eq!(template(Some(&rec("|RECORD=31|"))), "None");
    }

    #[test]
    fn special_strings_show_sheet_then_project_parameters() {
        let p = |n: &str, v: &str| Param { name: n.into(), value: v.into() };
        let (sheet, project) = (vec![p("Title", "Power")], vec![p("Title", "Board"), p("Revision", "B")]);
        assert_eq!(special("=title", &sheet, &project, "a.SchDoc", "P.PrjPcb"), "Power");
        assert_eq!(special("=Revision", &sheet, &project, "a.SchDoc", "P.PrjPcb"), "B");
        assert_eq!(special("=DocumentName", &sheet, &project, "a.SchDoc", "P.PrjPcb"), "a.SchDoc");
        assert_eq!(special("=Nothing", &sheet, &project, "a.SchDoc", "P.PrjPcb"), "*");
        assert_eq!(special("=ProjectName", &[p("ProjectName", "*")], &project, "a.SchDoc", "P.PrjPcb"), "P.PrjPcb", "a * stored by Altium is not a value");
        assert_eq!(special("x = 1", &sheet, &project, "a.SchDoc", "P.PrjPcb"), "x = 1");
    }

    /// A part's designator and comment are drawn where Altium shows them, with their font size,
    /// and hidden ones are not drawn, also on a turned and mirrored part.
    #[test]
    fn imported_labels_stay_where_altium_put_them() {
        let objs = vec![
            rec("|RECORD=31|FONTIDCOUNT=2|SIZE1=10|FONTNAME1=Times New Roman|SIZE2=8|FONTNAME2=Arial|"),
            rec("|RECORD=1|LOCATION.X=100|LOCATION.Y=200|ORIENTATION=1|CURRENTPARTID=1|"),
            rec("|RECORD=34|OWNERINDEX=1|LOCATION.X=120|LOCATION.Y=230|FONTID=2|TEXT=R1|NAME=Designator|"),
            rec("|RECORD=41|OWNERINDEX=1|LOCATION.X=120|LOCATION.Y=170|FONTID=2|NAME=Comment|TEXT=10k|"),
            rec("|RECORD=41|OWNERINDEX=1|LOCATION.X=120|LOCATION.Y=150|FONTID=2|NAME=Value|TEXT=10k|ISHIDDEN=T|"),
            rec("|RECORD=1|LOCATION.X=300|LOCATION.Y=200|CURRENTPARTID=1|"),
            rec("|RECORD=34|OWNERINDEX=5|LOCATION.X=300|LOCATION.Y=230|FONTID=2|TEXT=TP1|NAME=Designator|ISHIDDEN=T|"),
            rec("|RECORD=1|LOCATION.X=165|LOCATION.Y=220|ORIENTATION=2|ISMIRRORED=T|CURRENTPARTID=1|"),
            rec("|RECORD=34|OWNERINDEX=7|LOCATION.X=175|LOCATION.Y=230|FONTID=2|TEXT=D1|NAME=Designator|ISMIRRORED=T|"),
        ];
        let mut children: Vec<Vec<usize>> = vec![vec![]; objs.len()];
        for (i, r) in objs.iter().enumerate() {
            if let Some(o) = r.owner_index() {
                children[o].push(i);
            }
        }
        let f = fonts(Some(&objs[0]));
        let c = component(&objs, &children, 1, &f, None);
        let (d, v) = component_labels(&c);
        assert_eq!((d.text.as_str(), d.at, d.size, d.angle), ("R1", pt(mil(1200.0), mil(2300.0)), mil(80.0), 0.0));
        let v = v.unwrap();
        assert_eq!((v.text.as_str(), v.at), ("10k", pt(mil(1200.0), mil(1700.0))));
        assert!(coppercraft_model::params::component_params(&c).is_empty(), "the hidden Value is not drawn");
        assert!(!c.symbol.shapes.iter().any(|s| matches!(s, Shape::Text(_))), "no texts baked into the symbol");
        let tp = component(&objs, &children, 5, &f, None);
        assert!(component_labels(&tp).0.text.is_empty());
        // A turned and mirrored part's text still reads from where Altium anchors it.
        let (d, _) = component_labels(&component(&objs, &children, 7, &f, None));
        assert_eq!((d.at, d.angle, d.anchor), (pt(mil(1750.0), mil(2300.0)), 0.0, (0.0, 0.0)));
    }

    /// A part's shown texts and pins keep the fonts their records name.
    #[test]
    fn part_text_and_pin_fonts_come_from_the_table() {
        let objs = [
            rec("|RECORD=31|FONTIDCOUNT=2|SIZE1=10|FONTNAME1=Times New Roman|SIZE2=9|FONTNAME2=Arial|BOLD2=T|"),
            rec("|RECORD=1|LOCATION.X=100|LOCATION.Y=200|CURRENTPARTID=1|"),
            rec("|RECORD=34|OWNERINDEX=1|LOCATION.X=120|LOCATION.Y=230|FONTID=2|TEXT=R1|NAME=Designator|"),
            rec("|RECORD=41|OWNERINDEX=1|LOCATION.X=120|LOCATION.Y=170|FONTID=1|NAME=Comment|TEXT=10k|"),
            rec("|RECORD=2|OWNERINDEX=1|OWNERPARTID=1|LOCATION.X=100|LOCATION.Y=100|PINLENGTH=20|PINCONGLOMERATE=26|NAME=A|DESIGNATOR=1|NAME_CUSTOMFONTID=2|PINNAME_POSITIONCONGLOMERATE=16|DESIGNATOR_CUSTOMFONTID=1|PINDESIGNATOR_POSITIONCONGLOMERATE=16|"),
        ];
        let c = component(&objs, &[vec![], vec![2, 3, 4], vec![], vec![], vec![]], 1, &fonts(Some(&objs[0])), None);
        let tt = |family: &str, bold| TextFont::TrueType { family: family.into(), bold, italic: false };
        let shown = c.shown.as_ref().unwrap();
        let face = |name: &str| shown.iter().find(|t| t.name == name).unwrap().font.clone();
        assert_eq!(face("Designator"), Some(tt("Arial", true)));
        assert_eq!(face("Comment"), Some(tt("Times New Roman", false)));
        let pin = &c.symbol.pins[0];
        assert_eq!((pin.name_size, pin.name_font.clone()), (mil(90.0), Some(tt("Arial", true))));
        assert_eq!((pin.number_size, pin.number_font.clone()), (mil(100.0), Some(tt("Times New Roman", false))));
    }

    /// A package name framed inside a symbol is kept, centred, in its own colour; a pin keeps the
    /// custom font size Altium gave it.
    #[test]
    fn symbol_text_frames_and_pin_fonts_survive_import() {
        let objs = [
            rec("|RECORD=31|FONTIDCOUNT=2|SIZE1=10|FONTNAME1=Times New Roman|SIZE2=6|FONTNAME2=Times New Roman|SYSTEMFONT=1|"),
            rec("|RECORD=1|LOCATION.X=100|LOCATION.Y=100|CURRENTPARTID=1|"),
            rec("|RECORD=28|OWNERINDEX=1|OWNERPARTID=1|LOCATION.X=90|LOCATION.Y=100|CORNER.X=150|CORNER.Y=120|FONTID=1|TEXT=SOIC-8|TEXTCOLOR=16711680|"),
            rec("|RECORD=2|OWNERINDEX=1|OWNERPARTID=1|LOCATION.X=90|LOCATION.Y=100|PINLENGTH=20|PINCONGLOMERATE=26|NAME=A|DESIGNATOR=1|NAME_CUSTOMFONTID=2|PINNAME_POSITIONCONGLOMERATE=16|DESIGNATOR_CUSTOMFONTID=2|"),
        ];
        let c = component(&objs, &[vec![], vec![2, 3], vec![], vec![]], 1, &fonts(Some(&objs[0])), None);
        assert!(matches!(&c.symbol.shapes[..], [Shape::Text(t)] if t.text == "SOIC-8" && t.justify == Justify::TopCentre && t.at == pt(mil(200.0), mil(200.0))));
        assert_eq!(c.symbol.styles[0].color, Some(0x0000FF));
        assert_eq!((c.symbol.pins[0].name_size, c.symbol.pins[0].number_size), (mil(60.0), 0));
    }

    /// An Altium line or polyline with an arrow end keeps its head as an arrow-ended shape.
    #[test]
    fn line_end_shapes_become_arrow_heads() {
        let f = fonts(Some(&rec("|RECORD=31|")));
        let at_sheet = |k| match shape(&rec(k), &Frame::SHEET, &f) {
            Some(sh) => sh,
            None => panic!("no shape for {k}"),
        };
        let arrow = at_sheet("|RECORD=6|LINEWIDTH=1|STARTLINESHAPE=2|LOCATIONCOUNT=2|X1=20|Y1=10|X2=10|Y2=20|");
        assert!(matches!(arrow, Shape::ArrowLine { ref points, width, start_arrow: true, end_arrow: false, head_size: 0 } if points.len() == 2 && width == mil(10.0)));
        let tail = at_sheet("|RECORD=6|LINEWIDTH=1|ENDLINESHAPE=2|LOCATIONCOUNT=2|X1=20|Y1=10|X2=10|Y2=20|");
        assert!(matches!(tail, Shape::ArrowLine { start_arrow: false, end_arrow: true, .. }));
        let large = at_sheet("|RECORD=6|LINEWIDTH=1|ENDLINESHAPE=2|LINESHAPESIZE=1|LOCATIONCOUNT=2|X1=20|Y1=10|X2=10|Y2=20|");
        assert!(matches!(large, Shape::ArrowLine { end_arrow: true, head_size: 1, .. }));
        let plain = at_sheet("|RECORD=6|LINEWIDTH=1|LOCATIONCOUNT=2|X1=20|Y1=10|X2=10|Y2=20|");
        assert!(matches!(plain, Shape::Polyline { .. }));
        let line = at_sheet("|RECORD=13|LINEWIDTH=1|LOCATION.X=20|LOCATION.Y=10|CORNER.X=10|CORNER.Y=20|STARTLINESHAPE=2|");
        assert!(matches!(line, Shape::ArrowLine { start_arrow: true, .. }));
    }

    /// Dashed and dotted lines keep their style, and every drawn object keeps its colours (Altium
    /// stores them as BGR), so they come out the way Altium drew them.
    #[test]
    fn line_style_and_colours_survive_import() {
        let dashed = style_of(&rec("|RECORD=6|LINEWIDTH=1|LINESTYLE=1|COLOR=16711680|LOCATIONCOUNT=2|X1=1|Y1=1|X2=9|Y2=1|LINESTYLEEXT=1|"), true);
        assert_eq!((dashed.dash, dashed.color), (Dash::Dashed, Some(0x0000FF)));
        let dotted = style_of(&rec("|RECORD=13|LINESTYLE=2|COLOR=128|"), true);
        assert_eq!((dotted.dash, dotted.color), (Dash::Dotted, Some(0x800000)));
        assert_eq!(style_of(&rec("|RECORD=6|LINESTYLE=3|"), true).dash, Dash::DashDot);
        assert_eq!(style_of(&rec("|RECORD=6|"), true).dash, Dash::Solid);
        // Drawn objects that name no colour are black; a wire keeps the schematic's own colour.
        assert_eq!(style_of(&rec("|RECORD=6|"), true).color, Some(0));
        assert_eq!(style_of(&rec("|RECORD=27|"), false).color, None);
        // A solid shape fills with its area colour, an open one is a hollow outline.
        let solid = style_of(&rec("|RECORD=14|ISSOLID=T|AREACOLOR=11599871|COLOR=128|"), true);
        assert_eq!((solid.fill, solid.hollow), (Some(0xFFFFB0), false));
        assert!(style_of(&rec("|RECORD=14|AREACOLOR=11599871|"), true).hollow);
    }

    /// A part's shapes keep their own style by position, also when some have none.
    #[test]
    fn a_symbols_shapes_keep_their_styles() {
        let objs = vec![
            rec("|RECORD=31|"),
            rec("|RECORD=1|LOCATION.X=100|LOCATION.Y=200|CURRENTPARTID=1|"),
            rec("|RECORD=6|OWNERINDEX=1|OWNERPARTID=1|LINESTYLE=1|LOCATIONCOUNT=2|X1=0|Y1=0|X2=10|Y2=0|"),
            rec("|RECORD=14|OWNERINDEX=1|OWNERPARTID=1|LOCATION.X=0|LOCATION.Y=0|CORNER.X=10|CORNER.Y=10|ISSOLID=T|AREACOLOR=255|COLOR=128|"),
        ];
        let mut children: Vec<Vec<usize>> = vec![vec![]; objs.len()];
        for (i, r) in objs.iter().enumerate() {
            if let Some(o) = r.owner_index() {
                children[o].push(i);
            }
        }
        let c = component(&objs, &children, 1, &fonts(Some(&objs[0])), None);
        assert_eq!(c.symbol.shapes.len(), 2);
        assert_eq!(c.symbol.style(0).dash, Dash::Dashed);
        assert_eq!((c.symbol.style(1).fill, c.symbol.style(1).color), (Some(0xFF0000), Some(0x800000)));
    }

    /// The pins of the modes a part is not shown in are kept only when they differ from its own.
    #[test]
    fn display_modes_with_other_pins_are_kept() {
        let read = |shown: u32, count: u32, alternate: &[&str]| {
            let mut objs = vec![rec("|RECORD=31|"), rec(&format!("|RECORD=1|CURRENTPARTID=1|DISPLAYMODE={shown}|DISPLAYMODECOUNT={count}|"))];
            let pin = |mode: u32, part: u32, n: &str| rec(&format!("|RECORD=2|OWNERINDEX=1|OWNERPARTID={part}|OWNERPARTDISPLAYMODE={mode}|DESIGNATOR={n}|"));
            objs.extend([pin(0, 1, "1"), pin(0, 1, "2"), pin(0, 2, "7"), rec("|RECORD=14|OWNERINDEX=1|OWNERPARTID=1|OWNERPARTDISPLAYMODE=1|")]);
            objs.extend(alternate.iter().map(|n| pin(1, 1, n)));
            let children = vec![vec![], (2..objs.len()).collect(), vec![]];
            let children: Vec<Vec<usize>> = (0..objs.len()).map(|i| children.get(i).cloned().unwrap_or_default()).collect();
            component(&objs, &children, 1, &fonts(Some(&objs[0])), None).symbol.modes
        };
        assert_eq!(read(0, 2, &["2", "1"]), None, "the same pins in another order, and pin 7 is another unit's");
        let other = |shown, m: u32, pins: &[&str]| Some(DisplayModes { shown, others: [(m, pins.iter().map(|p| p.to_string()).collect())].into() });
        assert_eq!(read(0, 2, &["1", "3"]), other(0, 1, &["1", "3"]));
        assert_eq!(read(1, 2, &["1", "3"]), other(1, 0, &["1", "2"]));
        assert_eq!(read(0, 2, &[]), other(0, 1, &[]), "drawn without pins");
        assert_eq!(read(0, 1, &["1", "3"]), None, "a mode the part no longer has");
    }

    /// The date and time are filled in when printing, so they stay special strings.
    #[test]
    fn current_date_and_time_stay_special_strings() {
        assert_eq!(special("=CurrentDate", &[], &[], "a.SchDoc", "P.PrjPcb"), "=CurrentDate");
        assert_eq!(special("=CurrentTime", &[], &[], "a.SchDoc", "P.PrjPcb"), "=CurrentTime");
    }
}

/// A text frame's ALIGNMENT: as for ports none is centred; 1 is left, 2 right.
pub(crate) fn frame_align(code: i64) -> coppercraft_model::sch::FrameAlign {
    use coppercraft_model::sch::FrameAlign;
    match code {
        1 => FrameAlign::Left,
        2 => FrameAlign::Right,
        _ => FrameAlign::Centre,
    }
}

/// The ALIGNMENT [`frame_align`] reads as `a`.
pub(crate) fn align_code(a: coppercraft_model::sch::FrameAlign) -> i64 {
    use coppercraft_model::sch::FrameAlign;
    match a {
        FrameAlign::Centre => 0,
        FrameAlign::Left => 1,
        FrameAlign::Right => 2,
    }
}

/// A pin's own font size and face for its number or name; 0 and none when it uses the sheet's
/// system font.
fn pin_font(r: &Record, fonts: &Fonts, conglom: &str, id: &str) -> (i64, Option<TextFont>) {
    if int(r, conglom) & 16 == 0 {
        return (0, None);
    }
    let f = fonts.nth(int(r, id));
    (f.size, (!f.face.is_default()).then_some(f.face))
}

/// The name of the parameter a pin owns for its Connect To net (used only while the pin is hidden).
pub(crate) const HIDDEN_NET: &str = "HiddenNetName";

/// The records among `children` of the pins that component record `i` shows, in order: those of
/// the unit and display mode placed. [`component`] reads one pin of each.
pub(crate) fn pins_drawn(objs: &[Record], children: impl Iterator<Item = usize>, i: usize) -> Vec<usize> {
    let part = objs[i].get_i64("CURRENTPARTID").unwrap_or(1).max(1);
    let mode = int(&objs[i], "DISPLAYMODE");
    children.filter(|&k| objs[k].kind() == Some(T::Pin) && int(&objs[k], "OWNERPARTDISPLAYMODE") == mode && (int(&objs[k], "OWNERPARTID") <= 0 || int(&objs[k], "OWNERPARTID") == part)).collect()
}

/// A pin record as its part places it.
fn pin(o: &Record, f: &Frame, fonts: &Fonts) -> Pin {
    let conglom = int(o, "PINCONGLOMERATE");
    let (number_size, number_font) = pin_font(o, fonts, "PINDESIGNATOR_POSITIONCONGLOMERATE", "DESIGNATOR_CUSTOMFONTID");
    let (name_size, name_font) = pin_font(o, fonts, "PINNAME_POSITIONCONGLOMERATE", "NAME_CUSTOMFONTID");
    Pin {
        number: text(o, "DESIGNATOR"),
        name: text(o, "NAME"),
        at: f.p(at(o)),
        length: c(o, "PINLENGTH"),
        angle: f.angle((conglom & 3) as f64 * 90.0),
        electrical: pin_type(int(o, "ELECTRICAL")),
        hidden: conglom & 4 != 0,
        hide_name: conglom & 8 == 0,
        hide_number: conglom & 16 == 0,
        part: int(o, "OWNERPARTID").max(0) as u32,
        number_size,
        name_size,
        number_font,
        name_font,
        hidden_net: None,
        no_connect: false,
        own_name: None,
    }
}

/// Component record `i` with its children, drawing part `part` (default: the one placed).
pub(crate) fn component(objs: &[Record], children: &[Vec<usize>], i: usize, fonts: &Fonts, part: Option<i64>) -> Component {
    let r = &objs[i];
    let part = part.or_else(|| r.get_i64("CURRENTPARTID")).unwrap_or(1).max(1);
    let mode = int(r, "DISPLAYMODE");
    let mode_count = r.get_i64("DISPLAYMODECOUNT").unwrap_or(i64::MAX);
    let pl = Placement { at: at(r), rotation: int(r, "ORIENTATION") as f64 * 90.0, mirror: flag(r, "ISMIRRORED") };
    let f = Frame(pl);
    let mut symbol = Symbol::default();
    let mut params = vec![];
    let mut footprints: Vec<(bool, String)> = vec![];
    let mut designator = String::new();
    let mut shown = vec![];
    let mut modes: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    let show = |o: &Record, name: String| coppercraft_model::params::ParamText {
        name,
        at: f.p(at(o)),
        size: fonts.size(o),
        angle: f.angle(int(o, "ORIENTATION") as f64 * 90.0),
        justify: justify(int(o, "JUSTIFICATION")),
        show_name: flag(o, "SHOWNAME"),
        font: Some(fonts.font(o)).filter(|f| !f.is_default()),
    };
    for &k in &children[i] {
        let o = &objs[k];
        let owner_part = int(o, "OWNERPARTID");
        let of = int(o, "OWNERPARTDISPLAYMODE");
        let ours = owner_part <= 0 || owner_part == part;
        let mine = ours && of == mode;
        // A mode something is drawn in counts even without a pin; one past the count is a leftover.
        if ours && of < mode_count && !matches!(o.kind(), Some(T::Designator | T::Parameter | T::ImplementationList)) {
            let pins = modes.entry(of.max(0) as u32).or_default();
            if o.kind() == Some(T::Pin) {
                pins.insert(text(o, "DESIGNATOR"));
            }
        }
        match o.kind() {
            Some(T::Pin) if mine => {
                // The Connect To net is a parameter owned by the pin, not a field of it.
                let net = children[k].iter().map(|&m| &objs[m]).find(|p| p.kind() == Some(T::Parameter) && text(p, "NAME").eq_ignore_ascii_case(HIDDEN_NET)).map(|p| text(p, "TEXT"));
                symbol.pins.push(Pin { hidden_net: net, ..pin(o, &f, fonts) });
            }
            Some(T::Designator) => {
                designator = text(o, "TEXT");
                if !flag(o, "ISHIDDEN") {
                    shown.push(show(o, "Designator".into()));
                }
            }
            Some(T::Parameter) => {
                let (name, value) = (text(o, "NAME"), text(o, "TEXT"));
                if !flag(o, "ISHIDDEN") && !value.is_empty() {
                    shown.push(show(o, name.clone()));
                }
                params.push(Param { name, value });
            }
            Some(T::ImplementationList) => {
                for &m in &children[k] {
                    let im = &objs[m];
                    if im.kind() == Some(T::Implementation) && text(im, "MODELTYPE").eq_ignore_ascii_case("PCBLIB") {
                        footprints.push((flag(im, "ISCURRENT"), text(im, "MODELNAME")));
                    }
                }
            }
            // A text frame or note inside a symbol (a package name in its body): centred at the top.
            Some(T::TextFrame | T::Note) if mine => {
                let (a, b) = (at(o), corner(o));
                symbol.styles.resize(symbol.shapes.len(), Style::default());
                symbol.shapes.push(Shape::Text(Text { at: f.p(pt((a.x + b.x) / 2, a.y.max(b.y))), text: text(o, "TEXT").replace("~1", "\n"), size: fonts.size(o), angle: 0.0, justify: Justify::TopCentre, font: fonts.font(o) }));
                symbol.styles.push(Style { color: o.get_i64("TEXTCOLOR").map(rgb), ..Default::default() });
            }
            _ if mine => {
                if let Some(sh) = shape(o, &f, fonts) {
                    symbol.styles.resize(symbol.shapes.len(), Style::default());
                    symbol.shapes.push(sh);
                    symbol.styles.push(style_of(o, true));
                }
            }
            _ => {}
        }
    }
    footprints.sort_by_key(|(current, _)| !current);
    let mode = mode.max(0) as u32;
    if modes.values().any(|pins| Some(pins) != modes.get(&mode)) {
        modes.remove(&mode);
        symbol.modes = Some(DisplayModes { shown: mode, others: modes.into_iter().map(|(m, pins)| (m, pins.into_iter().collect())).collect() });
    }
    Component {
        designator,
        part: part as u32,
        part_count: (int(r, "PARTCOUNT") - 1).max(1) as u32,
        placement: pl,
        symbol,
        lib_ref: text(r, "LIBREFERENCE"),
        description: text(r, "COMPONENTDESCRIPTION"),
        params,
        footprints: footprints.into_iter().map(|(_, n)| n).collect(),
        unique_id: text(r, "UNIQUEID"),
        // Exactly the texts Altium shows, each where and as Altium draws it.
        shown: Some(shown),
        // The Design Item ID is kept only where it is not the library reference.
        attrs: coppercraft_model::sch::PartAttrs { kind: crate::part_type::read(|k| r.get_i64(k)).unwrap_or_default(), design_item_id: Some(text(r, "DESIGNITEMID")).filter(|id| *id != text(r, "LIBREFERENCE")).unwrap_or_default(), ..Default::default() },
    }
}
