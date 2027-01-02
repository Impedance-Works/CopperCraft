//! The records of a new schematic sheet.

use super::*;

/// One text record under construction.
pub(super) struct R(pub(super) Vec<(String, Vec<u8>)>);

impl R {
    pub(super) fn new(t: T) -> R {
        R(vec![("RECORD".into(), t.to_i32().to_string().into_bytes())])
    }
    pub(super) fn s(mut self, k: &str, v: impl ToString) -> R {
        self.0.push((k.into(), v.to_string().into_bytes()));
        self
    }
    /// A text value: as it is when plain ASCII, else with a `%UTF8%` twin as Altium writes it.
    pub(super) fn text(mut self, k: &str, v: &str) -> R {
        let v = v.replace('|', "?");
        if v.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            return self.s(k, v);
        }
        self.0.push((format!("%UTF8%{k}"), v.as_bytes().to_vec()));
        let plain = coppercraft_altium::sch::encode_cp1252(&v.replace(char::is_control, "?")).0;
        self.0.push((k.into(), plain));
        self
    }
    /// The value of a parameter, which Altium leaves out when it is empty.
    fn value(self, v: &str) -> R {
        if v.is_empty() { self } else { self.text("TEXT", v) }
    }
    pub(super) fn int(self, k: &str, v: i64) -> R {
        if v != 0 { self.s(k, v) } else { self }
    }
    pub(super) fn flag(self, k: &str, on: bool) -> R {
        if on { self.s(k, "T") } else { self }
    }
    /// A length or coordinate: whole 10 mil units, and the rest in `_FRAC`.
    fn c(self, k: &str, nm: i64) -> R {
        self.steps(k, e5(nm))
    }
    /// [`R::c`] of a length in 1/100000 mil, whole steps as from [`e5`].
    pub(super) fn steps(self, k: &str, v: i64) -> R {
        let (units, frac) = (v.div_euclid(1_000_000), v.rem_euclid(1_000_000) / 10);
        let r = self.s(k, units);
        if frac != 0 { r.s(&format!("{k}_FRAC"), frac) } else { r }
    }
    pub(super) fn at(self, p: Point) -> R {
        self.c("LOCATION.X", p.x).c("LOCATION.Y", p.y)
    }
    pub(super) fn corner(self, p: Point) -> R {
        self.c("CORNER.X", p.x).c("CORNER.Y", p.y)
    }
    pub(super) fn points(self, pts: &[Point]) -> R {
        let mut r = self.s("LOCATIONCOUNT", pts.len().min(PLAIN_POINTS));
        for (i, p) in pts.iter().enumerate() {
            if i == PLAIN_POINTS {
                r = r.s("EXTRALOCATIONCOUNT", pts.len() - i);
            }
            let [x, y] = point_names(i + 1);
            r = r.c(&x, p.x).c(&y, p.y);
        }
        r
    }
    pub(super) fn owner(self, o: Option<(usize, u32)>) -> R {
        match o {
            Some((i, part)) => self.s("OWNERINDEX", i).s("OWNERPARTID", part),
            None => self.s("OWNERPARTID", -1),
        }
    }
    /// [`R::owner`] of a graphic, which cannot be picked on its own in a part.
    fn drawn(self, o: Option<(usize, u32)>) -> R {
        self.owner(o).flag("ISNOTACCESIBLE", o.is_some())
    }
    pub(super) fn done(self) -> Record {
        Record::new_text(self.0)
    }
}

/// Altium line widths: smallest, small, medium, large (1, 10, 30, 50 mil).
fn line_width(nm: i64) -> i64 {
    let mil = nm as f64 / 25_400.0;
    [1.0, 10.0, 30.0, 50.0].iter().enumerate().min_by(|a, b| (a.1 - mil).abs().total_cmp(&(b.1 - mil).abs())).map_or(0, |(i, _)| i as i64)
}

pub(super) fn quarter(a: f64) -> i64 {
    (norm(a) / 90.0).round() as i64 % 4
}

pub(in crate::writeback) fn justification(j: Justify) -> i64 {
    use Justify::*;
    [BottomLeft, BottomCentre, BottomRight, MiddleLeft, MiddleCentre, MiddleRight, TopLeft, TopCentre, TopRight].iter().position(|&x| x == j).unwrap_or(0) as i64
}

/// Justification of an anchor: (0, 0) bottom left ... (1, 1) top right.
fn anchor_justification((x, y): (f64, f64)) -> i64 {
    let k = |v: f64| (v * 2.0).round().clamp(0.0, 2.0) as i64;
    k(y) * 3 + k(x)
}

pub(in crate::writeback) const BODY: i64 = 11_599_871;

pub(in crate::writeback) const LINE: i64 = 128;

const BLUE: i64 = 8_388_608;

const RED: i64 = 255;

/// Altium's fill of a sheet symbol, and of its entries.
const SYMBOL_FILL: i64 = 8_454_016;
const ENTRY_FILL: i64 = 8_454_143;

/// One line of the font table. A text that is turned names a font that is turned.
#[derive(Clone, PartialEq)]
pub(super) struct Face {
    pub(super) points: i64,
    pub(super) name: String,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) underline: bool,
    pub(super) rotation: i64,
}

impl Face {
    pub(super) fn plain(points: i64) -> Face {
        Face { points, name: "Times New Roman".into(), bold: false, italic: false, underline: false, rotation: 0 }
    }
}

/// The rotation of the font of a part's or a free text that is turned by `quarters`: it reads
/// upwards or as it is, never upside down.
fn turn(quarters: i64) -> i64 {
    quarters % 2 * 90
}

/// The symbol frame of a part into the sheet: the inverse of the importer's frame.
pub(super) struct Frame(pub(super) Placement);

impl Frame {
    pub(super) fn p(&self, q: Point) -> Point {
        self.0.apply(q)
    }
    /// A direction that mirrors with the part (pins, arcs, parameters).
    pub(super) fn angle(&self, a: f64) -> f64 {
        norm(if self.0.mirror { self.0.rotation + 180.0 - a } else { a + self.0.rotation })
    }
    /// Text turns with the part but is never mirrored.
    fn text_angle(&self, a: f64) -> f64 {
        norm(a + self.0.rotation)
    }
    fn swaps(&self) -> bool {
        (self.0.rotation.rem_euclid(180.0) - 90.0).abs() < 1.0
    }
}

const SHEET_FRAME: Frame = Frame(Placement { at: Point::ZERO, rotation: 0.0, mirror: false });

/// The first field of every sheet stream.
pub(super) const HEADER: &[u8] = b"Protel for Windows - Schematic Capture Binary File Version 5.0";

/// How far an entry sits from the top (or left end) of its box, in 1/100000 mil. Altium leaves out
/// either field when it is 0.
pub(super) fn from_top(r: R, down: i64) -> R {
    let (steps, rest) = super::super::ends::from_top(down);
    r.int("DISTANCEFROMTOP", steps).int("DISTANCEFROMTOP_FRAC1", rest)
}

/// The writer of one sheet: records in order and the font table they use.
pub(super) struct W {
    pub(super) recs: Vec<Record>,
    pub(super) fonts: Vec<Face>,
    pub(super) ids: BTreeSet<String>,
    pub(super) skipped: BTreeMap<&'static str, usize>,
    pub(super) links: Links,
    /// `Storage` blocks for the pictures written so far, and the file name each hash went under.
    pub(super) pictures: Vec<Vec<u8>>,
    pub(super) named: BTreeMap<String, String>,
    pub(super) ends: Ends,
    /// A library, whose pins have no ids.
    pub(super) library: bool,
    /// Whether the sheet came from Altium or KiCad, whose rule for hidden pins it keeps.
    pub(super) imported: bool,
}

impl W {
    /// The font id for a port's, sheet symbol's or the sheet's own font: the first, which is the
    /// system font, for one that has none.
    fn own_font(&mut self, font: &coppercraft_model::sch::Font) -> i64 {
        if font.is_default() { 1 } else { self.font_in(font.height(), &font.face, false) }
    }
    /// The font id for text `size` in `font`, else in the sheet's system face, which is how a text
    /// that names none is drawn.
    pub(super) fn text_font(&mut self, size: i64, font: Option<&coppercraft_model::pcb::TextFont>) -> i64 {
        match font {
            Some(f) => self.font_in(size, f, false),
            None => {
                let points = ((size as f64 / 254_000.0).round() as i64).max(1);
                self.face(Face { points, underline: false, rotation: 0, ..self.fonts[0].clone() })
            }
        }
    }
    /// The font id for a pin's number or name.
    pub(super) fn pin_font(&mut self, size: i64, font: Option<&coppercraft_model::pcb::TextFont>) -> i64 {
        let size = if size > 0 { size } else { self.fonts[0].points * 254_000 };
        self.text_font(size, font)
    }
    /// [`W::font`] in `font`: a bundled family under the name Altium knows it by.
    fn font_in(&mut self, size: i64, font: &coppercraft_model::pcb::TextFont, underline: bool) -> i64 {
        let plain = Face { underline, ..Face::plain(((size as f64 / 254_000.0).round() as i64).max(1)) };
        self.face(match font {
            coppercraft_model::pcb::TextFont::Stroke | coppercraft_model::pcb::TextFont::StrokeAltium => plain,
            coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } => Face { name: super::super::sch::altium_family(family).to_string(), bold: *bold, italic: *italic, ..plain },
        })
    }
    fn face(&mut self, want: Face) -> i64 {
        let i = self.fonts.iter().position(|f| *f == want).unwrap_or_else(|| {
            self.fonts.push(want);
            self.fonts.len() - 1
        });
        i as i64 + 1
    }
    /// Font `id` turned by `rotation` degrees.
    fn turned(&mut self, id: i64, rotation: i64) -> i64 {
        let face = self.fonts[id as usize - 1].clone();
        self.face(Face { rotation, ..face })
    }
    /// `r` with the font table.
    pub(super) fn font_table(&self, r: R) -> R {
        self.fonts.iter().enumerate().fold(r.s("FONTIDCOUNT", self.fonts.len()), |r, (i, f)| {
            let n = i + 1;
            r.s(&format!("SIZE{n}"), f.points).int(&format!("ROTATION{n}"), f.rotation).s(&format!("FONTNAME{n}"), &f.name).flag(&format!("BOLD{n}"), f.bold).flag(&format!("ITALIC{n}"), f.italic).flag(&format!("UNDERLINE{n}"), f.underline)
        })
    }
    pub(super) fn push(&mut self, r: Record) -> usize {
        self.recs.push(r);
        self.recs.len() - 1
    }
    /// A Parameter Set directive (record 43) at `at` with its parameters as children, stacked
    /// below it.
    fn param_set(&mut self, color: Option<u32>, (at, angle): (Point, f64), name: &str, params: &[Param], hidden: &[String], seed: &str) {
        let me = self.recs.len() - 1;
        let unique = self.unique("", seed);
        self.push(R::new(T::WarningSign).s("OWNERPARTID", -1).s("COLOR", ink(color, RED)).at(at).int("ORIENTATION", quarter(angle)).text("NAME", name).s("UNIQUEID", unique).done());
        for (k, p) in params.iter().enumerate() {
            let id = self.unique("", &format!("{seed}/{k}"));
            let below = Point { x: at.x, y: at.y - 2_540_000 * (k as i64 + 1) };
            self.push(R::new(T::Parameter).s("OWNERINDEX", me).s("OWNERPARTID", -1).s("COLOR", BLUE).s("FONTID", 1).flag("ISHIDDEN", hidden.contains(&p.name)).at(below).text("NAME", &p.name).value(&p.value).s("UNIQUEID", id).done());
        }
    }
    fn net_label(&mut self, l: &coppercraft_model::sch::Label, color: Option<u32>) -> R {
        let font = self.font_in(l.height(), &l.font, false);
        let font = self.turned(font, [0, 90, 0, 270][quarter(l.angle) as usize]);
        R::new(T::NetLabel).s("COLOR", ink(color, LINE)).s("FONTID", font).at(l.at).int("ORIENTATION", quarter(l.angle)).int("JUSTIFICATION", justification(l.justify)).text("TEXT", &l.text)
    }
    pub(super) fn unique(&mut self, native: &str, seed: &str) -> String {
        let want = if native.is_empty() { letters(seed, 0) } else { altium_id(native) };
        let id = std::iter::once(want).chain((1..).map(|k| letters(seed, k))).find(|id| !self.ids.contains(id)).unwrap_or_default();
        self.ids.insert(id.clone());
        id
    }

    /// A graphic in frame `f` in the colours of `style`, owned by `owner` when it belongs to a part.
    pub(super) fn shape(&mut self, s: &Shape, style: &Style, f: &Frame, owner: Option<(usize, u32)>) {
        let part = owner.is_some();
        let (line, fill) = shape_colours(s, part);
        let color = ink(style.color, line);
        let solid = |r: R, filled: bool, body: bool| match (style.fill, filled) {
            _ if style.hollow => r.s("AREACOLOR", fill),
            (Some(_), _) => r.flag("ISSOLID", true).s("AREACOLOR", ink(style.fill, fill)),
            (None, true) => r.flag("ISSOLID", true).s("AREACOLOR", fill),
            (None, false) => r.flag("ISSOLID", body).s("AREACOLOR", fill),
        };
        let dash = style.dash.to_altium();
        let boxed = |a: Point, b: Point| {
            let (a, b) = (f.p(a), f.p(b));
            (Point { x: a.x.min(b.x), y: a.y.min(b.y) }, Point { x: a.x.max(b.x), y: a.y.max(b.y) })
        };
        let r = match s {
            Shape::Line { a, b, width } => R::new(T::Line).drawn(owner).int("LINESTYLE", dash).int("LINESTYLEEXT", dash).at(f.p(*a)).corner(f.p(*b)).int("LINEWIDTH", line_width(*width)).int("COLOR", color),
            Shape::Polyline { points, width } => R::new(T::Polyline).drawn(owner).int("LINESTYLE", dash).int("LINESTYLEEXT", dash).int("LINEWIDTH", line_width(*width)).int("COLOR", color).points(&points.iter().map(|q| f.p(*q)).collect::<Vec<_>>()),
            Shape::Bezier { points, width } => R::new(T::Bezier).drawn(owner).int("LINEWIDTH", line_width(*width)).int("COLOR", color).points(&points.iter().map(|q| f.p(*q)).collect::<Vec<_>>()),
            Shape::Polygon { points, width, filled } => solid(R::new(T::Polygon).drawn(owner).int("LINEWIDTH", line_width(*width)).int("COLOR", color), *filled, false).points(&points.iter().map(|q| f.p(*q)).collect::<Vec<_>>()),
            Shape::Rect { a, b, width, filled } => {
                let (a, b) = boxed(*a, *b);
                solid(R::new(T::Rectangle).drawn(owner).at(a).corner(b).int("LINEWIDTH", line_width(*width)).int("COLOR", color), *filled, part)
            }
            Shape::RoundRect { a, b, radius, width, filled } => {
                let (a, b) = boxed(*a, *b);
                let rad = if f.swaps() { Point { x: radius.y, y: radius.x } } else { *radius };
                solid(R::new(T::RoundRect).drawn(owner).at(a).corner(b).c("CORNERXRADIUS", rad.x).c("CORNERYRADIUS", rad.y).int("LINEWIDTH", line_width(*width)).int("COLOR", color), *filled, part)
            }
            Shape::Arc { arc, width } => {
                let s = f.angle(arc.start);
                let w = if f.0.mirror { -arc.sweep } else { arc.sweep };
                let (sa, ea) = if w >= 0.0 { (s, s + w) } else { (s + w, s) };
                let (sa, ea) = (norm(sa), norm(sa) + (ea - sa));
                let ang = |v: f64| format!("{:.3}", v);
                R::new(T::Arc).drawn(owner).at(f.p(arc.centre)).c("RADIUS", arc.radius).s("STARTANGLE", ang(sa)).s("ENDANGLE", ang(ea)).int("LINEWIDTH", line_width(*width)).int("COLOR", color)
            }
            Shape::Ellipse { centre, radius, width, filled } => {
                let rad = if f.swaps() { Point { x: radius.y, y: radius.x } } else { *radius };
                solid(R::new(T::Ellipse).drawn(owner).at(f.p(*centre)).c("RADIUS", rad.x).c("SECONDARYRADIUS", rad.y).int("LINEWIDTH", line_width(*width)).int("COLOR", color), *filled, false)
            }
            Shape::Text(t) => {
                let (font, way) = (self.font_in(t.size, &t.font, false), quarter(f.text_angle(t.angle)));
                let font = self.turned(font, turn(way));
                R::new(T::Label).drawn(owner).at(f.p(t.at)).int("ORIENTATION", way).int("JUSTIFICATION", justification(t.justify)).s("FONTID", font).int("COLOR", color).text("TEXT", &t.text)
            }
        };
        self.push(r.done());
    }

    pub(super) fn component(&mut self, id: coppercraft_model::Id, c: &Component, room: &LabelRoom, seed: &str) {
        let pl = Placement { at: c.placement.at, rotation: quarter(c.placement.rotation) as f64 * 90.0, mirror: c.placement.mirror };
        let f = Frame(pl);
        // Each unit of a part has an id of its own, as in Altium.
        let uid = if c.unique_id.is_empty() { self.unique("", seed) } else { altium_id(&c.unique_id) };
        self.links.items.insert(id, (uid.clone(), c.lib_ref.clone()));
        let me = self.recs.len() - 1; // OWNERINDEX counts objects after the header record
        let r = R::new(T::Component)
            .text("LIBREFERENCE", &c.lib_ref)
            .text("COMPONENTDESCRIPTION", &c.description)
            .s("PARTCOUNT", c.part_count.max(1) + 1)
            .s("DISPLAYMODECOUNT", 1)
            .int("ORIENTATION", quarter(pl.rotation))
            .flag("ISMIRRORED", pl.mirror)
            .s("CURRENTPARTID", c.part.max(1))
            .s("OWNERPARTID", -1)
            .at(pl.at)
            .s("COLOR", LINE)
            .s("AREACOLOR", BODY)
            .text("DESIGNITEMID", c.design_item_id());
        let r = match crate::part_type::field(c.attrs.kind) {
            Ok(Some((k, n))) => r.s(k, n),
            _ => r,
        };
        let r = r.s("PARTIDLOCKED", "T").s("TARGETFILENAME", "*").s("UNIQUEID", uid);
        self.push(r.done());
        self.unit(me, &c.symbol, c.part.max(1), c.part_count > 1, &f, seed);
        for (u, symbol) in self.links.other_units(c) {
            self.unit(me, &symbol, u, true, &f, seed);
        }
        // Designator and parameters: exactly the shown ones visible, as the importer reads them;
        // with no list, Coppercraft's automatic places (designator above, comment below). The
        // comment drawn there is the Comment parameter, else the Value.
        let (auto_d, auto_k) = room.labels(c);
        let drawn = if coppercraft_model::param(&c.params, "Comment").is_some_and(|v| !v.is_empty()) { "Comment" } else { "Value" };
        let list = super::super::shown::texts(c);
        let shown = |name: &str| list.as_ref().and_then(|l| l.iter().find(|t| t.name.eq_ignore_ascii_case(name)));
        // Text placed or sized by hand is written as it draws, not as it was imported.
        let by_hand = |name: &str| {
            use coppercraft_model::part_text::{self, COMMENT_TEXT, DESIGNATOR_TEXT};
            let key = match () {
                _ if name.eq_ignore_ascii_case("Designator") => DESIGNATOR_TEXT,
                _ if name.eq_ignore_ascii_case(drawn) || name.eq_ignore_ascii_case("Comment") => COMMENT_TEXT,
                _ => return false,
            };
            let t = part_text::get(c, key);
            t.at.is_some() || t.auto || t.size > 0
        };
        let chosen_face = |name: &str| -> Option<coppercraft_model::pcb::TextFont> {
            use coppercraft_model::part_text::{self, COMMENT_TEXT, DESIGNATOR_TEXT};
            let key = match () {
                _ if name.eq_ignore_ascii_case("Designator") => DESIGNATOR_TEXT,
                _ if name.eq_ignore_ascii_case(drawn) || name.eq_ignore_ascii_case("Comment") => COMMENT_TEXT,
                _ => return None,
            };
            let font = part_text::get(c, key).font;
            (!font.is_default()).then_some(font)
        };
        let place = |w: &mut W, r: R, name: &str| -> R {
            let chosen = chosen_face(name);
            if let Some(t) = shown(name).filter(|_| !by_hand(name)) {
                let font = t.font.as_ref().or(chosen.as_ref());
                let (font, way) = (w.text_font(t.size, font), quarter(f.angle(t.angle)));
                let font = w.turned(font, turn(way));
                return r.at(f.p(t.at)).int("ORIENTATION", way).int("JUSTIFICATION", justification(t.justify)).s("FONTID", font).flag("SHOWNAME", t.show_name);
            }
            let auto = match () {
                _ if c.shown.is_some() && !by_hand(name) => None,
                _ if name.eq_ignore_ascii_case("Designator") => Some(&auto_d),
                _ if name.eq_ignore_ascii_case(drawn) => auto_k.as_ref(),
                _ => None,
            };
            match auto {
                Some(l) => {
                    let (font, way) = (w.text_font(l.size, chosen.as_ref()), quarter(l.angle));
                    let font = w.turned(font, turn(way));
                    r.at(l.at).int("ORIENTATION", way).int("JUSTIFICATION", anchor_justification(l.anchor)).s("FONTID", font)
                }
                None => r.at(pl.at).s("FONTID", 1).flag("ISHIDDEN", true),
            }
        };
        let d = R::new(T::Designator).s("OWNERINDEX", me).s("OWNERPARTID", -1).s("NAME", "Designator").s("COLOR", BLUE).s("READONLYSTATE", 1).s("INDEXINSHEET", -1).s("UNIQUEID", self.unique("", &format!("{seed}/designator"))).text("TEXT", &c.designator);
        let d = place(self, d, "Designator").done();
        self.push(d);
        // Names starting with `_` are our own notes on the part.
        let needs_comment = super::super::needs_comment(c);
        for (k, p) in c.params.iter().filter(|p| !p.name.starts_with('_')).enumerate() {
            let text = if needs_comment && p.name.eq_ignore_ascii_case("Comment") && p.value.is_empty() { "=Value" } else { p.value.as_str() };
            let r = R::new(T::Parameter).s("OWNERINDEX", me).s("OWNERPARTID", -1).s("COLOR", BLUE).text("NAME", &p.name).value(text).s("UNIQUEID", self.unique("", &format!("{seed}/param/{k}")));
            let r = if p.name.eq_ignore_ascii_case("Comment") { r.s("INDEXINSHEET", -1) } else { r };
            let r = place(self, r, &p.name).done();
            self.push(r);
        }
        if needs_comment && coppercraft_model::param(&c.params, "Comment").is_none() {
            let r = R::new(T::Parameter).s("OWNERINDEX", me).s("OWNERPARTID", -1).s("COLOR", BLUE).text("NAME", "Comment").text("TEXT", "=Value").at(pl.at).flag("ISHIDDEN", true).s("UNIQUEID", self.unique("", &format!("{seed}/param/comment"))).s("INDEXINSHEET", -1).done();
            self.push(r);
        }
        if !c.footprints.is_empty() {
            let list = self.push(R::new(T::ImplementationList).s("OWNERINDEX", me).done()) - 1;
            for (k, fp) in c.footprints.iter().enumerate() {
                let r = footprint_link(list, fp, k == 0).s("UNIQUEID", self.unique("", &format!("{seed}/footprint/{k}")));
                let link = self.push(r.done()) - 1;
                for r in link_records(link) {
                    self.push(r);
                }
            }
        }
    }
}

/// The link of part model list `list` to footprint `fp`.
fn footprint_link(list: usize, fp: &str, current: bool) -> R {
    R::new(T::Implementation).s("OWNERINDEX", list).text("MODELNAME", fp).s("MODELTYPE", "PCBLIB").s("DATAFILECOUNT", 1).text("MODELDATAFILEENTITY0", fp).s("MODELDATAFILEKIND0", "PCBLib").flag("ISCURRENT", current).s("INDEXINSHEET", -1)
}

/// What stands under footprint link `link`: its pin map, empty as pin 1 is pad 1, and its parameters.
fn link_records(link: usize) -> [Record; 2] {
    [T::MapDefinerList, T::ImplParams].map(|t| R::new(t).s("OWNERINDEX", link).done())
}

/// A model list for a part in a file that has none, its link to footprint `fp` and what is under that.
pub(in crate::writeback) fn footprint_records(fp: &str) -> [Record; 4] {
    let [map, params] = link_records(1);
    [R::new(T::ImplementationList).s("OWNERINDEX", 0).done(), footprint_link(0, fp, true).done(), map, params]
}

/// A hidden parameter for the part with record `part`, without a name yet.
pub(in crate::writeback) fn param_record(part: &Record) -> Record {
    let mut r = R::new(T::Parameter).s("OWNERINDEX", 0).s("OWNERPARTID", -1).s("COLOR", BLUE).flag("ISHIDDEN", true).done();
    for k in ["LOCATION.X", "LOCATION.X_FRAC", "LOCATION.Y", "LOCATION.Y_FRAC"] {
        if let Some(v) = part.get(k) {
            r.set(k, v.to_vec());
        }
    }
    r
}

/// An object's own colour as Altium numbers it, else `usual`.
pub(super) fn ink(own: Option<u32>, usual: impl Into<i64>) -> i64 {
    own.map_or(usual.into(), |c| i64::from(crate::sch::rgb(c.into())))
}

/// The line and fill colours Altium stores for a shape without its own, as the screen draws it:
/// `part` is whether it belongs to a symbol rather than the sheet. A sheet shape is blue with the
/// sheet's pale fill; a symbol's lines, arcs and polygons are blue and its box and ellipse are the
/// body colours; text on either is the designator blue. The screen's `0x0000FF`, `0xE8F0FF` and
/// `0x000080` are turned to Altium's byte order by `rgb`.
pub(in crate::writeback) fn shape_colours(s: &Shape, part: bool) -> (i64, i64) {
    let blue = i64::from(crate::sch::rgb(0x0000FF));
    let area = i64::from(crate::sch::rgb(0xE8F0FF));
    let text = i64::from(crate::sch::rgb(0x000080));
    if matches!(s, Shape::Text(_)) {
        return (text, BODY);
    }
    if !part {
        return (blue, area);
    }
    match s {
        Shape::Rect { filled, .. } | Shape::RoundRect { filled, .. } => (LINE, if *filled { LINE } else { BODY }),
        Shape::Polygon { filled, .. } => (blue, if *filled { blue } else { BODY }),
        Shape::Ellipse { .. } => (LINE, BODY),
        _ => (blue, BODY),
    }
}

const IO: [PortIo; 4] = [PortIo::Unspecified, PortIo::Output, PortIo::Input, PortIo::Bidirectional];

fn io_type(io: PortIo) -> i64 {
    IO.iter().position(|&x| x == io).unwrap_or(0) as i64
}

pub(super) fn sheet_doc(sheet: &Sheet, images: &BTreeMap<String, Vec<u8>>, file: &str, renamed: &BTreeMap<String, String>, links: &mut Links, report: &mut Report) -> coppercraft_altium::Result<Vec<u8>> {
    let mut w = W { recs: vec![], fonts: vec![], ids: std::mem::take(&mut links.ids), skipped: BTreeMap::new(), links: std::mem::take(links), pictures: vec![], named: BTreeMap::new(), ends: Ends::new(sheet), library: false, imported: sheet.is_imported() };
    w.ids.extend(links::native_ids(sheet));
    // Font 1 is the system font, which pins and everything without a font of its own use.
    w.font_in(sheet.system_font.height(), &sheet.system_font.face, false);
    // The header record, then the sheet record (object 0), filled in once the fonts are known.
    w.push(R(vec![]).done());
    w.push(R::new(T::Sheet).done());
    // Parts keep their ids, so nothing drawn before them gets one of those.
    w.ids.extend(sheet.items.iter().filter_map(|i| if let Kind::Component(c) = &i.kind { Some(&c.unique_id) } else { None }).filter(|id| !id.is_empty()).map(|id| altium_id(id)));
    let room = LabelRoom::new(sheet);
    for (n, it) in sheet.items.iter().enumerate() {
        let seed = format!("{file}/{n}");
        let r = match &it.kind {
            Kind::Component(c) => {
                w.component(it.id, c, &room, &seed);
                continue;
            }
            Kind::Shape(s) => {
                w.shape(s, &it.style, &SHEET_FRAME, None);
                continue;
            }
            Kind::Text(t) => {
                w.shape(&Shape::Text(t.clone()), &it.style, &SHEET_FRAME, None);
                continue;
            }
            Kind::TextFrame(f) => {
                let font = w.font_in(f.size, &f.font, f.style.underline);
                let r = R::new(if f.note { T::Note } else { T::TextFrame }).at(f.a).corner(f.b).s("FONTID", font).s("COLOR", colour(f.style.border_color, LINE)).s("AREACOLOR", colour(f.style.fill_color, if f.note { 0x00A8_F5FF } else { BODY })).flag("COLLAPSED", f.is_collapsed()).flag("SHOWBORDER", f.border).flag("ISSOLID", f.fill).flag("WORDWRAP", !f.style.no_wrap).flag("CLIPTORECT", true).int("ALIGNMENT", crate::sch::align_code(f.style.align)).text("TEXT", &f.text.replace("\r\n", "\n").replace('\n', "~1"));
                let r = match f.color {
                    Some(c) => r.int("TEXTCOLOR", i64::from(crate::sch::rgb(c.into()))),
                    None => r,
                };
                if f.note { r.text("AUTHOR", &f.author) } else { r }
            }
            Kind::Wire { points, style } => {
                let (width, color) = crate::sch::line_fields(style, crate::sch::WIRE_WIDTH);
                R::new(T::Wire).s("LINEWIDTH", width).s("COLOR", color).points(points)
            }
            Kind::Bus { points, style } => {
                let (width, color) = crate::sch::line_fields(style, crate::sch::BUS_WIDTH);
                R::new(T::Bus).s("LINEWIDTH", width).s("COLOR", color).points(points)
            }
            Kind::BusEntry { a, b } => R::new(T::BusEntry).s("LINEWIDTH", 1).s("COLOR", ink(it.style.color, BLUE)).at(*a).corner(*b),
            Kind::Junction { at } => R::new(T::Junction).s("COLOR", ink(it.style.color, LINE)).at(*at),
            Kind::NoErc { at, violation: None } => R::new(T::NoErc).s("COLOR", ink(it.style.color, RED)).s("SYMBOL", "Thin Cross").flag("ISACTIVE", true).flag("SUPPRESSALL", true).at(*at),
            Kind::NetLabel(l) => w.net_label(l, it.style.color),
            Kind::PowerPort(p) => {
                let style = PowerStyle::ALL.iter().position(|&s| s == p.style).unwrap_or(2);
                let font = w.own_font(&p.font);
                R::new(T::PowerPort).s("FONTID", font).s("COLOR", ink(it.style.color, LINE)).int("STYLE", style as i64).at(p.at).int("ORIENTATION", quarter(p.angle)).s("SHOWNETNAME", if p.show_net { "T" } else { "F" }).text("TEXT", &p.net)
            }
            Kind::Port(p) => {
                let font = w.own_font(&p.font);
                let r = R::new(T::Port)
                .s("FONTID", font)
                .int("STYLE", p.style_code())
                .int("IOTYPE", io_type(p.io))
                .int("ALIGNMENT", p.align.code())
                .steps("WIDTH", w.ends.width(p))
                .c("HEIGHT", p.height)
                .s("AREACOLOR", ink(it.style.fill, super::super::PORT_FILL))
                .s("COLOR", ink(it.style.color, LINE))
                .s("TEXTCOLOR", ink(p.text_color, LINE))
                .at(p.at)
                .text("NAME", &p.name);
                harness::typed(r, w.links.carried.get(&(n, 0)))
            }
            Kind::SheetSymbol(s) => {
                let me = w.recs.len() - 1;
                let unique = w.unique("", &seed);
                w.links.items.insert(it.id, (unique.clone(), String::new()));
                let places: Vec<(Side, i64)> = s.entries.iter().map(|e| (e.side, e.offset)).collect();
                let (size, down) = w.ends.edges(s.at, s.size, &places);
                w.push(R::new(T::SheetSymbol).s("OWNERPARTID", -1).at(s.at).steps("XSIZE", size.0).steps("YSIZE", size.1).s("COLOR", ink(it.style.color, LINE)).s("AREACOLOR", ink(it.style.fill, SYMBOL_FILL)).flag("ISSOLID", true).s("SYMBOLTYPE", "Normal").s("UNIQUEID", unique).done());
                let (font, file_font) = (w.own_font(&s.name_font), w.own_font(&s.file_font));
                let below = Point { x: s.at.x, y: s.at.y - s.size.y - 1_270_000 };
                w.push(R::new(T::SheetName).s("OWNERINDEX", me).s("OWNERPARTID", -1).s("COLOR", BLUE).s("FONTID", font).at(Point { x: s.at.x, y: s.at.y + 500_000 }).text("TEXT", &s.name).done());
                let child = written_as(renamed, &s.file);
                w.push(R::new(T::FileName).s("OWNERINDEX", me).s("OWNERPARTID", -1).s("COLOR", BLUE).s("FONTID", file_font).at(below).text("TEXT", &child).done());
                for (k, (e, down)) in s.entries.iter().zip(down).enumerate() {
                    let side = [Side::Left, Side::Right, Side::Top, Side::Bottom].iter().position(|&x| x == e.side).unwrap_or(0);
                    let r = from_top(R::new(T::SheetEntry).s("OWNERINDEX", me).s("OWNERPARTID", -1).int("SIDE", side as i64), down).int("IOTYPE", io_type(e.io)).s("STYLE", 3).s("COLOR", LINE).s("AREACOLOR", ENTRY_FILL).s("TEXTCOLOR", LINE).s("TEXTFONTID", w.own_font(&e.font)).s("TEXTSTYLE", "Full").s("ARROWKIND", "Block & Triangle").text("NAME", &e.name);
                    w.push(harness::typed(r, w.links.carried.get(&(n, k))).done());
                }
                continue;
            }
            Kind::CompileMask { a, b } => {
                w.push(mask_record(*a, *b, &it.style));
                continue;
            }
            // A blanket is a dashed polygon; its parameters ride on a Parameter Set directive
            // touching its first corner, as Altium attaches them.
            Kind::Blanket(b) => {
                // One drawn here has no looks of its own, and gets the ones Altium gives a new blanket.
                let own = it.style != Style::default();
                let r = R::new(T::Blanket).s("OWNERPARTID", -1).s("LINEWIDTH", 1).int("LINESTYLE", if own { it.style.dash.to_altium() } else { 1 }).s("COLOR", ink(it.style.color, LINE)).s("AREACOLOR", ink(it.style.fill, BODY)).flag("ISSOLID", !own || it.style.fill.is_some()).flag("TRANSPARENT", true);
                w.push(r.points(&b.points).done());
                if b.tag.is_some() || !b.name.is_empty() || !b.params.is_empty() {
                    let (at, angle) = b.tag.unwrap_or((b.points.first().copied().unwrap_or_default(), 0.0));
                    w.param_set(it.style.color, (at, angle), &b.name, &b.params, &b.hidden, &seed);
                }
                continue;
            }
            Kind::ParameterSet(p) => {
                w.param_set(it.style.color, (p.at, p.angle), &p.name, &p.params, &p.hidden, &seed);
                continue;
            }
            Kind::Image(m) => {
                let Some(png) = images.get(&m.hash) else {
                    *w.skipped.entry("pictures missing from the project").or_default() += 1;
                    continue;
                };
                let name = picture_name(&m.hash);
                if w.named.insert(m.hash.clone(), name.clone()).is_none() {
                    w.pictures.push(storage_block(&name, png));
                }
                w.push(picture_record(m, &name));
                continue;
            }
            // Written to a stream of their own below; a name becomes a net label on the harness.
            Kind::HarnessConnector(_) => continue,
            Kind::SignalHarness { points, name, .. } => {
                let Some(l) = harness::label(points, name) else { continue };
                w.net_label(&l, None)
            }
            other => {
                *w.skipped.entry(kind_name(other)).or_default() += 1;
                continue;
            }
        };
        let r = r.owner(None);
        let known = matches!(it.kind, Kind::Wire { .. } | Kind::NetLabel(_) | Kind::PowerPort(_) | Kind::Port(_) | Kind::NoErc { .. });
        let r = if known { r.s("UNIQUEID", w.unique("", &seed)) } else { r };
        w.push(r.done());
    }
    for (k, p) in sheet.params.iter().enumerate() {
        let id = w.unique("", &format!("{file}/param/{k}"));
        w.push(R::new(T::Parameter).owner(None).s("COLOR", BLUE).s("FONTID", 1).flag("ISHIDDEN", true).text("NAME", &p.name).value(&p.value).s("UNIQUEID", id).done());
    }
    for (what, n) in std::mem::take(&mut w.skipped) {
        report.warnings.push(format!("{file}: {n} {what} not written (Altium files from scratch do not carry these yet)"));
    }
    // The sheet record: the font table and one of Altium's paper sizes, or a custom sheet of the
    // drawing's size. Zones and margin are only a custom sheet's.
    let size = if sheet.size.x > 0 && sheet.size.y > 0 { sheet.size } else { Point { x: 279_400_000, y: 215_900_000 } };
    let framed = (sheet.frame.x_zones, sheet.frame.y_zones, sheet.frame.margin) != (0, 0, 0);
    let style = crate::sch::sheet_style(size).filter(|_| !framed);
    let sh = w.font_table(R::new(T::Sheet))
        .s("USEMBCS", "T")
        .s("ISBOC", "T")
        .s("HOTSPOTGRIDON", "T")
        .s("HOTSPOTGRIDSIZE", 4)
        .s("SYSTEMFONT", 1)
        .flag("BORDERON", settings::border(sheet))
        .flag("TITLEBLOCKON", settings::title_block(&sheet.template))
        .s("SHEETNUMBERSPACESIZE", 4)
        .s("AREACOLOR", ink(sheet.frame.sheet_color, crate::sch::PAPER_COLOR))
        .s("SNAPGRIDON", "T")
        .s("SNAPGRIDSIZE", 10)
        .s("VISIBLEGRIDON", "T")
        .s("VISIBLEGRIDSIZE", 10)
        .c("CUSTOMX", size.x)
        .c("CUSTOMY", size.y);
    let sh = match style {
        Some((n, portrait)) => sh.int("SHEETSTYLE", n).int("WORKSPACEORIENTATION", portrait.into()),
        None => sh
            .flag("USECUSTOMSHEET", true)
            .s("CUSTOMXZONES", settings::zones(sheet.frame.x_zones, settings::ZONES.0))
            .s("CUSTOMYZONES", settings::zones(sheet.frame.y_zones, settings::ZONES.1))
            .s("CUSTOMMARGINWIDTH", settings::margin(sheet)),
    };
    let sh = sh.s("DISPLAY_UNIT", sheet.display_unit.unwrap_or_else(|| display_unit(&w.recs)));
    w.recs[1] = sh.done();
    w.recs[0] = R(vec![("HEADER".into(), HEADER.to_vec())]).s("WEIGHT", w.recs.len() - 1).done();
    let extra = harness::stream(&mut w, sheet, file);
    w.links.ids = w.ids;
    *links = w.links;
    let header = coppercraft_altium::sch::RecordStream { records: w.recs, trailing: vec![] };
    let storage = storage_stream(None, &w.pictures)?;
    let mut c = coppercraft_altium::ole::Compound::default();
    c.streams.push(coppercraft_altium::ole::Stream { path: "/FileHeader".into(), data: header.encode()? });
    c.streams.push(coppercraft_altium::ole::Stream { path: "/Storage".into(), data: storage });
    if let Some(extra) = extra {
        c.streams.push(coppercraft_altium::ole::Stream { path: "/Additional".into(), data: extra.encode()? });
    }
    c.to_bytes()
}
