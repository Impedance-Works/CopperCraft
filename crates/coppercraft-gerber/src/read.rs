//! Reading fabrication files back: Gerber (RS-274X and X2) and Excellon drill files, from any
//! CAM tool, into shapes in nanometres. The Gerber preview draws these, so what it shows is what
//! the fab will see, not the board they came from.

use coppercraft_geom::{Coord, Point, Rect, pt};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// One drawn object. Strokes have round ends; arcs are already flattened.
#[derive(Debug, Clone, PartialEq)]
pub enum Geom {
    Disc { at: Point, d: Coord },
    Stroke { width: Coord, pts: Vec<Point> },
    Poly(Vec<Point>),
}

/// A shape and its polarity: `clear` objects erase what was drawn before them on the layer.
#[derive(Debug, Clone, PartialEq)]
pub struct Obj {
    pub geom: Geom,
    pub clear: bool,
}

/// What a file is, from its X2 FileFunction or, failing that, its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Copper,
    Mask,
    Paste,
    Legend,
    Profile,
    Drill,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
    Inner,
    Both,
}

/// One fabrication file, parsed.
#[derive(Debug, Clone)]
pub struct Layer {
    /// The file name.
    pub name: String,
    /// The X2 file function (`Copper,L1,Top`), empty when the file has none.
    pub function: String,
    pub kind: Kind,
    pub side: Side,
    /// Copper layer number from the top, 1 based, when the file says.
    pub copper: Option<u32>,
    pub objs: Vec<Obj>,
    /// The file is in negative (`TF.FilePolarity,Negative`, Altium's internal planes and the
    /// masks): what it draws is where there is no copper or mask.
    pub negative: bool,
    /// Lines the reader skipped as not understood, for the warning list.
    pub skipped: usize,
}

/// X2 attributes recorded with the definitions or drawn objects to which they apply.
#[derive(Debug, Default)]
pub struct X2 {
    pub file: BTreeMap<String, String>,
    /// Aperture definition (without its D code) and its effective attributes.
    pub apertures: Vec<(String, BTreeMap<String, String>)>,
    /// Index into the layer geometry and its effective TO and aperture TA attributes.
    pub objects: Vec<(usize, BTreeMap<String, String>)>,
}

impl Layer {
    /// Whether the fab would see copper (or ink) at `p`: the last object covering it decides,
    /// dark or clear.
    pub fn dark_at(&self, p: Point) -> bool {
        let seg = |a: Point, b: Point| coppercraft_geom::distance_to_segment(p, a, b);
        let mut on = false;
        for o in &self.objs {
            let hit = match &o.geom {
                Geom::Disc { at, d } => seg(*at, *at) <= *d as f64 / 2.0,
                Geom::Stroke { width, pts } if pts.len() == 1 => seg(pts[0], pts[0]) <= *width as f64 / 2.0,
                Geom::Stroke { width, pts } => pts.windows(2).any(|w| seg(w[0], w[1]) <= *width as f64 / 2.0),
                Geom::Poly(ring) => coppercraft_geom::ring_contains(ring, p),
            };
            if hit {
                on = !o.clear;
            }
        }
        on
    }

    pub fn extent(&self) -> Rect {
        let mut r = Rect::EMPTY;
        for o in &self.objs {
            match &o.geom {
                Geom::Disc { at, d } => {
                    r.add(pt(at.x - d / 2, at.y - d / 2));
                    r.add(pt(at.x + d / 2, at.y + d / 2));
                }
                Geom::Stroke { width, pts } => {
                    for p in pts {
                        r.add(pt(p.x - width / 2, p.y - width / 2));
                        r.add(pt(p.x + width / 2, p.y + width / 2));
                    }
                }
                Geom::Poly(pts) => pts.iter().for_each(|p| r.add(*p)),
            }
        }
        r
    }

    /// Whether this is a non-plated drill layer: its X2 function says so, or its name does when
    /// the file has none (`board-NPTH.drl`).
    pub fn non_plated(&self) -> bool {
        self.function.contains("NonPlated") || (self.kind == Kind::Drill && self.function.is_empty() && has_tag(&self.name.to_ascii_lowercase(), "npth"))
    }
}

/// The copper layer number an X2 file function names, if it says.
fn copper_from_function(function: &str) -> Option<u32> {
    let mut f = function.split(',').map(str::trim);
    if f.next()? != "Copper" {
        return None;
    }
    f.next()?.trim_start_matches('L').parse().ok()
}

/// The number after `prefix` when the rest is all digits.
fn number_after(s: &str, prefix: &str) -> Option<u32> {
    let digits = s.strip_prefix(prefix)?;
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Whether `tag` starts a layer name in `s`, not a piece of a longer word.
fn has_tag(s: &str, tag: &str) -> bool {
    s.match_indices(tag).any(|(at, _)| at == 0 || !s.as_bytes()[at - 1].is_ascii_alphanumeric())
}

/// The copper layer number from the top in a KiCad inner layer name: `In10.Cu` and `In10_Cu` are 11.
fn inner_copper_number(s: &str) -> Option<u32> {
    for (at, _) in s.match_indices("in") {
        if at > 0 && s.as_bytes()[at - 1].is_ascii_alphanumeric() {
            continue;
        }
        let rest = &s[at + 2..];
        let digits = rest.bytes().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 {
            continue;
        }
        let after = &rest[digits..];
        let Some(after) = after.strip_prefix("_cu").or_else(|| after.strip_prefix(".cu")) else { continue };
        if !(after.is_empty() || after.starts_with('.')) {
            continue;
        }
        if let Ok(n) = rest[..digits].parse::<u32>()
            && n > 0
        {
            return n.checked_add(1);
        }
    }
    None
}

/// Classify a file from its function, or its name when it has none (Protel and KiCad names).
fn classify(name: &str, function: &str) -> (Kind, Side, Option<u32>) {
    let f: Vec<&str> = function.split(',').map(str::trim).collect();
    let side_of = |s: &str| match s {
        "Top" => Side::Top,
        "Bot" => Side::Bottom,
        "Inr" => Side::Inner,
        _ => Side::Both,
    };
    match f[0] {
        "Copper" => {
            let n = copper_from_function(function);
            return (Kind::Copper, f.get(2).map_or(Side::Inner, |s| side_of(s)), n);
        }
        "Soldermask" => return (Kind::Mask, side_of(f.get(1).unwrap_or(&"")), None),
        "Paste" => return (Kind::Paste, side_of(f.get(1).unwrap_or(&"")), None),
        "Legend" => return (Kind::Legend, side_of(f.get(1).unwrap_or(&"")), None),
        "Profile" => return (Kind::Profile, Side::Both, None),
        "Plated" | "NonPlated" => return (Kind::Drill, Side::Both, None),
        "" => {}
        _ => return (Kind::Other, Side::Both, None),
    }
    let n = name.to_ascii_lowercase();
    let ext = n.rsplit_once('.').map_or("", |e| e.1);
    let protel = match ext {
        "gtl" => Some((Kind::Copper, Side::Top, Some(1))),
        "gbl" => Some((Kind::Copper, Side::Bottom, None)),
        "gts" => Some((Kind::Mask, Side::Top, None)),
        "gbs" => Some((Kind::Mask, Side::Bottom, None)),
        "gtp" => Some((Kind::Paste, Side::Top, None)),
        "gbp" => Some((Kind::Paste, Side::Bottom, None)),
        "gto" => Some((Kind::Legend, Side::Top, None)),
        "gbo" => Some((Kind::Legend, Side::Bottom, None)),
        "gko" | "gm1" => Some((Kind::Profile, Side::Both, None)),
        "drl" | "txt" | "xln" | "exc" => Some((Kind::Drill, Side::Both, None)),
        // Altium's internal planes (GP1...) and mid layers (G1...), and KiCad's inner layers.
        _ => {
            if number_after(ext, "gp").is_some_and(|n| n > 0) {
                Some((Kind::Copper, Side::Inner, None))
            } else {
                number_after(ext, "g").filter(|n| *n > 0).map(|n| (Kind::Copper, Side::Inner, n.checked_add(1)))
            }
        }
    };
    if let Some(protel) = protel {
        return protel;
    }
    let has = |s: &str| has_tag(&n, s);
    if has("f_cu") || has("f.cu") {
        return (Kind::Copper, Side::Top, Some(1));
    }
    if has("b_cu") || has("b.cu") {
        return (Kind::Copper, Side::Bottom, None);
    }
    if let Some(copper) = inner_copper_number(&n) {
        return (Kind::Copper, Side::Inner, Some(copper));
    }
    if has("f_mask") || has("f.mask") {
        return (Kind::Mask, Side::Top, None);
    }
    if has("b_mask") || has("b.mask") {
        return (Kind::Mask, Side::Bottom, None);
    }
    if has("f_paste") || has("f.paste") {
        return (Kind::Paste, Side::Top, None);
    }
    if has("b_paste") || has("b.paste") {
        return (Kind::Paste, Side::Bottom, None);
    }
    if has("f_silk") || has("f.silk") {
        return (Kind::Legend, Side::Top, None);
    }
    if has("b_silk") || has("b.silk") {
        return (Kind::Legend, Side::Bottom, None);
    }
    if has("edge") {
        return (Kind::Profile, Side::Both, None);
    }
    (Kind::Other, Side::Both, None)
}

/// Is this file name one the preview reads?
pub fn is_fab_file(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let ext = n.rsplit_once('.').map_or("", |e| e.1);
    matches!(ext, "gbr" | "ger" | "pho" | "art" | "drl" | "xln" | "exc" | "gtl" | "gbl" | "gts" | "gbs" | "gtp" | "gbp" | "gto" | "gbo" | "gko" | "gm1")
        || ["g", "gp", "gm"].iter().any(|p| number_after(ext, p).is_some_and(|n| n > 0))
}

/// Read one file's text: Excellon when it looks like a drill file, else Gerber.
pub fn read_text(name: &str, text: &str) -> Layer {
    read_text_inner(name, text, None)
}

/// Read a fabrication layer and capture the X2 metadata of a Gerber file.
pub fn read_text_with_x2(name: &str, text: &str) -> (Layer, X2) {
    let mut attributes = X2::default();
    let layer = read_text_inner(name, text, Some(&mut attributes));
    (layer, attributes)
}

fn read_text_inner(name: &str, text: &str, x2: Option<&mut X2>) -> Layer {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let drill = text.lines().take(40).any(|l| {
        let l = l.trim();
        l == "M48" || l.starts_with("; #@! TF.FileFunction,Plated") || l.starts_with("; #@! TF.FileFunction,NonPlated")
    });
    let (objs, function, skipped) = if drill { excellon(text) } else { gerber(text, x2) };
    let from_function = copper_from_function(&function).is_some();
    // A drill file is one whatever its name ends in.
    let (kind, side, mut copper) = classify(name, if drill && function.is_empty() { "Plated" } else { &function });
    // Altium names no X2 file function on its copper but writes the layer's place in the stack.
    if kind == Kind::Copper
        && !from_function
        && let Some(n) = text.lines().take(40).find_map(|l| l.split("Layer_Physical_Order=").nth(1)).and_then(|n| n.trim_end_matches('*').trim().parse().ok())
    {
        copper = Some(n);
    }
    let negative = text.lines().take(60).any(|l| l.contains("TF.FilePolarity,Negative"));
    Layer { name: name.to_string(), function, kind, side, copper, objs, negative, skipped }
}

/// The most a zip may unpack to, all its files together, and the most files in it. A large board's
/// files are some 50 MB; a hostile zip of 3 MB can hold 3 GB.
const MAX_UNZIPPED: u64 = 1 << 30;
const MAX_ZIPPED_FILES: usize = 10_000;

/// The files of the zip at `path` whose path in it `keep` accepts, with those paths. The reason
/// for a refusal names no file.
pub fn unzip(path: &Path, keep: impl Fn(&str) -> bool) -> Result<Vec<(String, Vec<u8>)>, String> {
    unzip_within(path, keep, MAX_UNZIPPED)
}

fn unzip_within(path: &Path, keep: impl Fn(&str) -> bool, max: u64) -> Result<Vec<(String, Vec<u8>)>, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("it cannot be opened: {e}"))?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| format!("it is not a zip file: {e}"))?;
    if z.len() > MAX_ZIPPED_FILES {
        return Err(format!("it holds {} files, more than the {MAX_ZIPPED_FILES} a zip of fabrication files may have: unzip the ones you need into a folder and give that", z.len()));
    }
    let (mut out, mut left) = (vec![], max);
    for i in 0..z.len() {
        let e = z.by_index(i).map_err(|e| format!("a file in it cannot be read: {e}"))?;
        let name = e.name().map(|n| n.to_string()).unwrap_or_default();
        if !e.is_file() || !keep(&name) {
            continue;
        }
        // What the zip says of its sizes is not trusted: count what comes out.
        let mut bytes = vec![];
        std::io::Read::read_to_end(&mut std::io::Read::take(e, left + 1), &mut bytes).map_err(|e| format!("a file in it cannot be read: {e}"))?;
        left = left.checked_sub(bytes.len() as u64).ok_or_else(|| format!("it unpacks to more than {} MB, so it may be damaged or made to fill the memory: if you trust it, unzip it into a folder and give that", max >> 20))?;
        out.push((name, bytes));
    }
    Ok(out)
}

/// Read a zip of fabrication files, a folder of them, or one file. Files that are not Gerber or
/// drill files (the BOM, the job file, readme) are left out.
pub fn read_path(path: &Path) -> Result<Vec<Layer>, String> {
    let mut files: Vec<(String, String)> = Vec::new();
    let is_zip = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if path.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if p.is_file() && is_fab_file(&name) {
                files.push((name, String::from_utf8_lossy(&std::fs::read(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?).into_owned()));
            }
        }
    } else if is_zip {
        let base = |n: &str| n.rsplit('/').next().unwrap_or("").to_string();
        let unzipped = unzip(path, |n| is_fab_file(&base(n))).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        files.extend(unzipped.into_iter().map(|(n, b)| (base(&n), String::from_utf8_lossy(&b).into_owned())));
    } else {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        files.push((name, String::from_utf8_lossy(&std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?).into_owned()));
    }
    if files.is_empty() {
        return Err(format!("no Gerber or drill files in {} (they end .gbr, .drl, .gtl and so on)", path.display()));
    }
    let mut layers: Vec<Layer> = files.iter().map(|(n, t)| read_text(n, t)).collect();
    layers.sort_by_key(order);
    Ok(layers)
}

/// The stack order, top to bottom, that the preview lists layers in.
pub fn order(l: &Layer) -> (u32, u32, String) {
    let rank = |s: Side| match s {
        Side::Top => 0,
        Side::Inner | Side::Both => 1,
        Side::Bottom => 2,
    };
    let k = match (l.kind, l.side) {
        (Kind::Legend, Side::Top) => 0,
        (Kind::Paste, Side::Top) => 1,
        (Kind::Mask, Side::Top) => 2,
        (Kind::Copper, s) => 3 + rank(s),
        (Kind::Mask, _) => 6,
        (Kind::Paste, _) => 7,
        (Kind::Legend, _) => 8,
        (Kind::Drill, _) => 9,
        (Kind::Profile, _) => 10,
        _ => 11,
    };
    (k, l.copper.unwrap_or(0), l.name.clone())
}

// ---------------------------------------------------------------------------------------------
// Gerber

#[derive(Debug, Clone)]
enum Aperture {
    Circle(f64),
    Rect(f64, f64),
    Obround(f64, f64),
    Polygon(f64, u32, f64),
    Macro(String, Vec<f64>),
}

/// Arcs are flattened to this many nanometres of chord error.
const ARC_ERR: f64 = 2_000.0;

/// Nanometres as a coordinate: not finite or past ten metres becomes 0.
fn coord_nm(v: f64) -> Coord {
    if v.is_finite() && v.abs() <= 1e10 { v.round() as Coord } else { 0 }
}

fn arc_points(s: Point, e: Point, c: (f64, f64), cw: bool, out: &mut Vec<Point>) {
    let (sx, sy) = (s.x as f64 - c.0, s.y as f64 - c.1);
    let (ex, ey) = (e.x as f64 - c.0, e.y as f64 - c.1);
    let r = sx.hypot(sy).max(1.0);
    let a0 = sy.atan2(sx);
    let mut a1 = ey.atan2(ex);
    if cw {
        while a1 >= a0 - 1e-9 {
            a1 -= std::f64::consts::TAU;
        }
    } else {
        while a1 <= a0 + 1e-9 {
            a1 += std::f64::consts::TAU;
        }
    }
    let step = 2.0 * (1.0 - ARC_ERR / r).clamp(-1.0, 1.0).acos().max(0.01);
    let n = (((a1 - a0).abs() / step).ceil() as usize).clamp(2, 720);
    for i in 1..n {
        let a = a0 + (a1 - a0) * i as f64 / n as f64;
        out.push(pt(coord_nm(c.0 + r * a.cos()), coord_nm(c.1 + r * a.sin())));
    }
    out.push(e);
}

fn circle_poly(at: (f64, f64), d: f64, n: usize, rot: f64) -> Vec<Point> {
    (0..n).map(|i| {
        let a = (rot + 360.0 * i as f64 / n as f64).to_radians();
        pt(coord_nm(at.0 + d / 2.0 * a.cos()), coord_nm(at.1 + d / 2.0 * a.sin()))
    }).collect()
}

fn rect_poly(c: (f64, f64), w: f64, h: f64, rot: f64) -> Vec<Point> {
    let (s, co) = rot.to_radians().sin_cos();
    [(-w, -h), (w, -h), (w, h), (-w, h)]
        .iter()
        .map(|(x, y)| {
            let (x, y) = (x / 2.0, y / 2.0);
            pt(coord_nm(c.0 + x * co - y * s), coord_nm(c.1 + x * s + y * co))
        })
        .collect()
}

fn rot_pt(x: f64, y: f64, rot: f64) -> (f64, f64) {
    let (s, c) = rot.to_radians().sin_cos();
    (x * c - y * s, x * s + y * c)
}

/// Evaluate a macro expression: numbers, `$n`, + - x / and brackets.
fn eval(e: &str, vars: &HashMap<u32, f64>) -> f64 {
    fn expr(t: &[u8], i: &mut usize, v: &HashMap<u32, f64>, depth: usize) -> f64 {
        let mut x = term(t, i, v, depth);
        while *i < t.len() && matches!(t[*i], b'+' | b'-') {
            let op = t[*i];
            *i += 1;
            let y = term(t, i, v, depth);
            x = if op == b'+' { x + y } else { x - y };
        }
        x
    }
    fn term(t: &[u8], i: &mut usize, v: &HashMap<u32, f64>, depth: usize) -> f64 {
        let mut x = atom(t, i, v, depth);
        while *i < t.len() && matches!(t[*i], b'x' | b'X' | b'/') {
            let op = t[*i];
            *i += 1;
            let y = atom(t, i, v, depth);
            x = if op == b'/' { if y == 0.0 { 0.0 } else { x / y } } else { x * y };
        }
        x
    }
    fn atom(t: &[u8], i: &mut usize, v: &HashMap<u32, f64>, depth: usize) -> f64 {
        if depth > 32 {
            return 0.0;
        }
        match t.get(*i) {
            Some(b'(') => {
                *i += 1;
                let x = expr(t, i, v, depth + 1);
                if t.get(*i) == Some(&b')') {
                    *i += 1;
                }
                x
            }
            Some(b'-') => {
                *i += 1;
                -atom(t, i, v, depth + 1)
            }
            Some(b'+') => {
                *i += 1;
                atom(t, i, v, depth + 1)
            }
            Some(b'$') => {
                *i += 1;
                let s = *i;
                while *i < t.len() && t[*i].is_ascii_digit() {
                    *i += 1;
                }
                std::str::from_utf8(&t[s..*i]).ok().and_then(|n| n.parse().ok()).and_then(|n| v.get(&n)).copied().unwrap_or(0.0)
            }
            _ => {
                let s = *i;
                while *i < t.len() && (t[*i].is_ascii_digit() || t[*i] == b'.') {
                    *i += 1;
                }
                std::str::from_utf8(&t[s..*i]).ok().and_then(|n| n.parse().ok()).unwrap_or(0.0)
            }
        }
    }
    let t: Vec<u8> = e.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    expr(&t, &mut 0, vars, 0)
}

struct Gb<'a> {
    /// Nanometres per coordinate unit.
    unit: f64,
    /// Nanometres per unit of aperture sizes (mm or inch).
    size: f64,
    int: u32,
    dec: u32,
    trailing: bool,
    macros: HashMap<String, Vec<String>>,
    aps: HashMap<u32, Aperture>,
    cur_ap: Option<u32>,
    at: Point,
    mode: u8,
    single_quadrant: bool,
    incremental: bool,
    region: Option<Vec<Vec<Point>>>,
    clear: bool,
    objs: Vec<Obj>,
    function: String,
    skipped: usize,
    x2: Option<&'a mut X2>,
    aperture_attributes: BTreeMap<String, String>,
    attributes_by_aperture: HashMap<u32, BTreeMap<String, String>>,
    object_attributes: BTreeMap<String, String>,
}

impl Gb<'_> {
    fn coord(&self, s: &str) -> Coord {
        let neg = s.starts_with('-');
        let digits = s.trim_start_matches(['-', '+']);
        let v: f64 = if digits.contains('.') {
            digits.parse::<f64>().unwrap_or(0.0) * 10f64.powi(self.dec as i32)
        } else if self.trailing {
            // Trailing zeros kept, leading ones left out: the digits are left aligned in a field
            // of `int + dec`.
            let want = (self.int + self.dec) as usize;
            format!("{digits:0<want$}").parse::<f64>().unwrap_or(0.0)
        } else {
            digits.parse::<f64>().unwrap_or(0.0)
        };
        let v = if neg { -v } else { v };
        coord_nm(v * self.unit)
    }

    fn set_units(&mut self, inch: bool) {
        self.size = if inch { 25_400_000.0 } else { 1_000_000.0 };
        self.unit = self.size / 10f64.powi(self.dec as i32);
    }

    fn push(&mut self, geom: Geom, clear: bool) {
        self.push_object(geom, clear, false);
    }

    fn push_object(&mut self, geom: Geom, clear: bool, region: bool) {
        if let Some(x2) = &mut self.x2 {
            // Regions use the active attribute dictionary. Strokes and flashes use the
            // aperture definition's attributes from the time of its ADD command.
            let aperture = if region {
                Some(&self.aperture_attributes).filter(|values| !values.is_empty())
            } else {
                self.cur_ap.and_then(|d| self.attributes_by_aperture.get(&d))
            };
            if !self.object_attributes.is_empty() || aperture.is_some() {
                let mut attributes = self.object_attributes.clone();
                attributes.extend(aperture.into_iter().flat_map(|values| values.iter()).map(|(name, value)| (format!("TA{name}"), value.clone())));
                x2.objects.push((self.objs.len(), attributes));
            }
        }
        self.objs.push(Obj { geom, clear: clear != self.clear });
    }

    fn flash(&mut self, at: Point) {
        let Some(ap) = self.cur_ap.and_then(|n| self.aps.get(&n)).cloned() else { return };
        let s = self.size;
        let c = (at.x as f64, at.y as f64);
        match ap {
            Aperture::Circle(d) => self.push(Geom::Disc { at, d: coord_nm(d * s) }, false),
            Aperture::Rect(w, h) => self.push(Geom::Poly(rect_poly(c, w * s, h * s, 0.0)), false),
            Aperture::Obround(w, h) => {
                let (w, h) = (w * s, h * s);
                let r = w.min(h);
                let (dx, dy) = if w > h { ((w - h) / 2.0, 0.0) } else { (0.0, (h - w) / 2.0) };
                let a = pt(coord_nm(c.0 - dx), coord_nm(c.1 - dy));
                let b = pt(coord_nm(c.0 + dx), coord_nm(c.1 + dy));
                self.push(Geom::Stroke { width: coord_nm(r), pts: vec![a, b] }, false);
            }
            Aperture::Polygon(d, n, rot) => self.push(Geom::Poly(circle_poly(c, d * s, n.clamp(3, 12) as usize, rot)), false),
            Aperture::Macro(name, params) => self.flash_macro(&name, &params, c),
        }
    }

    fn flash_macro(&mut self, name: &str, params: &[f64], c: (f64, f64)) {
        let Some(body) = self.macros.get(name).cloned() else {
            self.skipped += 1;
            return;
        };
        let s = self.size;
        let mut vars: HashMap<u32, f64> = params.iter().enumerate().map(|(i, v)| (i as u32 + 1, *v)).collect();
        let at = |x: f64, y: f64, rot: f64| {
            let (x, y) = rot_pt(x * s, y * s, rot);
            (c.0 + x, c.1 + y)
        };
        let p = |q: (f64, f64)| pt(coord_nm(q.0), coord_nm(q.1));
        for prim in body {
            let prim = prim.trim();
            if prim.is_empty() || (prim.starts_with('0') && !prim.starts_with("0.")) {
                continue;
            }
            if let Some(def) = prim.strip_prefix('$') {
                if let Some((n, e)) = def.split_once('=') {
                    let v = eval(e, &vars);
                    if let Ok(n) = n.trim().parse() {
                        vars.insert(n, v);
                    }
                }
                continue;
            }
            let a: Vec<f64> = prim.split(',').map(|e| eval(e, &vars)).collect();
            let g = |i: usize| a.get(i).copied().unwrap_or(0.0);
            let clear = g(1) == 0.0;
            match g(0) as u32 {
                1 => {
                    let ctr = at(g(3), g(4), g(5));
                    self.push(Geom::Disc { at: p(ctr), d: coord_nm(g(2) * s) }, clear);
                }
                20 => {
                    let (a0, a1) = (at(g(3), g(4), g(7)), at(g(5), g(6), g(7)));
                    let (dx, dy) = (a1.0 - a0.0, a1.1 - a0.1);
                    let len = dx.hypot(dy).max(1e-9);
                    let (nx, ny) = (-dy / len * g(2) * s / 2.0, dx / len * g(2) * s / 2.0);
                    let poly = vec![p((a0.0 + nx, a0.1 + ny)), p((a1.0 + nx, a1.1 + ny)), p((a1.0 - nx, a1.1 - ny)), p((a0.0 - nx, a0.1 - ny))];
                    self.push(Geom::Poly(poly), clear);
                }
                21 => {
                    let (w, h, rot) = (g(2) * s, g(3) * s, g(6));
                    let ctr = at(g(4), g(5), rot);
                    self.push(Geom::Poly(rect_poly(ctr, w, h, rot)), clear);
                }
                4 => {
                    let n = (g(2) as usize).saturating_add(1);
                    // The points must be there; a missing turn at the end means none.
                    let need = n.checked_mul(2).and_then(|k| k.checked_add(3));
                    if need.is_none_or(|need| a.len() < need) {
                        self.skipped += 1;
                        continue;
                    }
                    let poly = (0..n).map(|i| p(at(g(3 + 2 * i), g(4 + 2 * i), g(5 + 2 * n - 2)))).collect();
                    self.push(Geom::Poly(poly), clear);
                }
                5 => {
                    let ctr = at(g(3), g(4), g(6));
                    self.push(Geom::Poly(circle_poly(ctr, g(5) * s, (g(2) as usize).clamp(3, 12), g(6))), clear);
                }
                7 => {
                    // Thermal: the ring, less the four gaps, which a preview can do without.
                    let ctr = at(g(1), g(2), g(6));
                    let (od, id) = (g(3) * s, g(4) * s);
                    let w = ((od - id) / 2.0).max(1.0);
                    let mut ring = circle_poly(ctr, (od + id) / 2.0, 48, 0.0);
                    ring.push(ring[0]);
                    self.push(Geom::Stroke { width: coord_nm(w), pts: ring }, false);
                }
                _ => self.skipped += 1,
            }
        }
    }

    fn stroke(&mut self, pts: Vec<Point>) {
        let Some(ap) = self.cur_ap.and_then(|n| self.aps.get(&n)).cloned() else { return };
        let w = match ap {
            Aperture::Circle(d) | Aperture::Polygon(d, _, _) => d,
            Aperture::Rect(w, h) | Aperture::Obround(w, h) => w.min(h),
            Aperture::Macro(..) => {
                self.skipped += 1;
                return;
            }
        };
        self.push(Geom::Stroke { width: coord_nm(w * self.size), pts }, false);
    }

    fn arc_centre(&self, s: Point, e: Point, i: Coord, j: Coord, cw: bool) -> (f64, f64) {
        if !self.single_quadrant {
            return ((s.x + i) as f64, (s.y + j) as f64);
        }
        // Single quadrant: I and J are unsigned; the centre is the one equidistant from both ends
        // whose arc runs the right way and spans at most 90 degrees.
        let mut best = ((s.x + i) as f64, (s.y + j) as f64);
        let mut err = f64::MAX;
        for (si, sj) in [(1, 1), (1, -1), (-1, 1), (-1, -1)] {
            let c = ((s.x + si * i) as f64, (s.y + sj * j) as f64);
            let (r0, r1) = ((s.x as f64 - c.0).hypot(s.y as f64 - c.1), (e.x as f64 - c.0).hypot(e.y as f64 - c.1));
            let a0 = (s.y as f64 - c.1).atan2(s.x as f64 - c.0);
            let a1 = (e.y as f64 - c.1).atan2(e.x as f64 - c.0);
            let mut sweep = if cw { a0 - a1 } else { a1 - a0 };
            if sweep < 0.0 {
                sweep += std::f64::consts::TAU;
            }
            let d = (r0 - r1).abs() + if sweep > std::f64::consts::FRAC_PI_2 + 1e-3 { 1e12 } else { 0.0 };
            if d < err {
                err = d;
                best = c;
            }
        }
        best
    }

    fn word(&mut self, w: &str) {
        let w = w.trim();
        if w.is_empty() {
            return;
        }
        if w.starts_with("G04") || w.starts_with("G4 ") || w == "G4" {
            return;
        }
        let b = w.as_bytes();
        let mut i = 0;
        let (mut x, mut y, mut ii, mut jj, mut d): (Option<Coord>, Option<Coord>, Coord, Coord, Option<u32>) = (None, None, 0, 0, None);
        while i < b.len() {
            let letter = b[i];
            if !letter.is_ascii() {
                i += w[i..].chars().next().map_or(1, char::len_utf8);
                self.skipped += 1;
                continue;
            }
            i += 1;
            let s = i;
            while i < b.len() && (b[i].is_ascii_digit() || matches!(b[i], b'-' | b'+' | b'.')) {
                i += 1;
            }
            let num = &w[s..i];
            match letter {
                b'G' => match num.parse::<u32>().unwrap_or(99) {
                    1 => self.mode = 1,
                    2 => self.mode = 2,
                    3 => self.mode = 3,
                    36 => self.region = Some(Vec::new()),
                    37 => {
                        if let Some(rs) = self.region.take() {
                            for r in rs.into_iter().filter(|r| r.len() >= 3) {
                                self.push_object(Geom::Poly(r), false, true);
                            }
                        }
                    }
                    74 => self.single_quadrant = true,
                    75 => self.single_quadrant = false,
                    54 | 55 => {}
                    70 => self.set_units(true),
                    71 => self.set_units(false),
                    90 => self.incremental = false,
                    91 => self.incremental = true,
                    _ => self.skipped += 1,
                },
                b'X' => x = Some(self.coord(num)),
                b'Y' => y = Some(self.coord(num)),
                b'I' => ii = self.coord(num),
                b'J' => jj = self.coord(num),
                b'D' => d = num.parse().ok(),
                b'M' => return,
                _ => {
                    self.skipped += 1;
                    return;
                }
            }
        }
        // A coordinate with no D code repeats the last operation (deprecated, but seen): D01.
        let d = match d {
            Some(d) => d,
            None if x.is_some() || y.is_some() => 1,
            None => return,
        };
        if d >= 10 {
            self.cur_ap = Some(d);
            return;
        }
        let to = if self.incremental {
            pt(self.at.x + x.unwrap_or(0), self.at.y + y.unwrap_or(0))
        } else {
            pt(x.unwrap_or(self.at.x), y.unwrap_or(self.at.y))
        };
        let from = self.at;
        match d {
            1 => {
                let mut pts = vec![from];
                if self.mode == 1 {
                    pts.push(to);
                } else {
                    let cw = self.mode == 2;
                    let c = self.arc_centre(from, to, ii, jj, cw);
                    if from == to && !self.single_quadrant {
                        // A full circle: two halves, so the flattening has a direction.
                        let opp = pt(coord_nm(2.0 * c.0 - from.x as f64), coord_nm(2.0 * c.1 - from.y as f64));
                        arc_points(from, opp, c, cw, &mut pts);
                        arc_points(opp, to, c, cw, &mut pts);
                    } else {
                        arc_points(from, to, c, cw, &mut pts);
                    }
                }
                if let Some(rs) = &mut self.region {
                    match rs.last_mut() {
                        Some(r) if r.last() == Some(&from) => r.extend_from_slice(&pts[1..]),
                        _ => rs.push(pts),
                    }
                } else {
                    self.stroke(pts);
                }
            }
            2 => {
                if let Some(rs) = &mut self.region {
                    rs.push(vec![to]);
                }
            }
            3 => self.flash(to),
            _ => self.skipped += 1,
        }
        self.at = to;
    }

    fn extended(&mut self, block: &str) {
        let mut parts = block.split('*').map(str::trim).filter(|p| !p.is_empty());
        let Some(first) = parts.next() else { return };
        if let Some(name) = first.strip_prefix("AM") {
            self.macros.insert(name.to_string(), parts.map(str::to_string).collect());
            return;
        }
        for cmd in std::iter::once(first).chain(parts) {
            if let Some(f) = cmd.strip_prefix("FS") {
                self.trailing = f.contains('T');
                if let Some(xi) = f.find('X') {
                    let dg: Vec<u32> = f[xi + 1..].chars().take(2).filter_map(|c| c.to_digit(10)).collect();
                    if dg.len() == 2 {
                        (self.int, self.dec) = (dg[0].min(8), dg[1].min(8));
                    }
                }
                let inch = self.size > 2_000_000.0;
                self.set_units(inch);
            } else if cmd == "MOIN" {
                self.set_units(true);
            } else if cmd == "MOMM" {
                self.set_units(false);
            } else if cmd == "LPD" {
                self.clear = false;
            } else if cmd == "LPC" {
                self.clear = true;
            } else if let Some(f) = cmd.strip_prefix("TF.FileFunction,") {
                self.function = f.to_string();
                self.attribute(cmd);
            } else if let Some(def) = cmd.strip_prefix("ADD") {
                let n: String = def.chars().take_while(char::is_ascii_digit).collect();
                let rest = &def[n.len()..];
                let (shape, args) = rest.split_once(',').unwrap_or((rest, ""));
                let v: Vec<f64> = args.split('X').filter_map(|a| a.trim().parse().ok()).collect();
                let g = |i: usize| v.get(i).copied().unwrap_or(0.0);
                let ap = match shape {
                    "C" => Aperture::Circle(g(0)),
                    "R" => Aperture::Rect(g(0), g(1)),
                    "O" => Aperture::Obround(g(0), g(1)),
                    "P" => Aperture::Polygon(g(0), g(1) as u32, g(2)),
                    m => Aperture::Macro(m.to_string(), v.clone()),
                };
                if let Ok(n) = n.parse() {
                    self.aps.insert(n, ap);
                    if let Some(x2) = &mut self.x2 {
                        x2.apertures.push((rest.to_string(), self.aperture_attributes.clone()));
                        if self.aperture_attributes.is_empty() {
                            self.attributes_by_aperture.remove(&n);
                        } else {
                            self.attributes_by_aperture.insert(n, self.aperture_attributes.clone());
                        }
                    }
                }
            } else if cmd.starts_with('T') {
                self.attribute(cmd);
            } else if cmd.starts_with("IP") || cmd.starts_with("OF") || cmd.starts_with("IN") || cmd.starts_with("LN") || cmd.starts_with("AS") || cmd.starts_with("SF") || cmd.starts_with("MI") || cmd.starts_with("IR") {
                // Obsolete image parameters: nothing to draw.
            } else {
                // Step and repeat, mirroring, scaling and anything newer: counted, not drawn.
                self.skipped += 1;
            }
        }
    }

    fn attribute(&mut self, cmd: &str) {
        let Some(x2) = &mut self.x2 else { return };
        let (name, value) = cmd.split_once(',').unwrap_or((cmd, ""));
        if let Some(name) = name.strip_prefix("TF") {
            x2.file.insert(name.to_string(), value.to_string());
        } else if let Some(name) = name.strip_prefix("TA") {
            self.aperture_attributes.insert(name.to_string(), value.to_string());
        } else if let Some(name) = name.strip_prefix("TO") {
            self.object_attributes.insert(format!("TO{name}"), value.to_string());
        } else if let Some(name) = name.strip_prefix("TD") {
            if name.is_empty() {
                self.aperture_attributes.clear();
                self.object_attributes.clear();
            } else {
                self.aperture_attributes.remove(name);
                self.object_attributes.remove(&format!("TO{name}"));
            }
        }
    }
}

fn gerber(text: &str, x2: Option<&mut X2>) -> (Vec<Obj>, String, usize) {
    let mut g = Gb {
        unit: 1.0,
        size: 1_000_000.0,
        int: 4,
        dec: 6,
        trailing: false,
        macros: HashMap::new(),
        aps: HashMap::new(),
        cur_ap: None,
        at: Point::ZERO,
        mode: 1,
        single_quadrant: false,
        incremental: false,
        region: None,
        clear: false,
        objs: Vec::new(),
        function: String::new(),
        skipped: 0,
        x2,
        aperture_attributes: BTreeMap::new(),
        attributes_by_aperture: HashMap::new(),
        object_attributes: BTreeMap::new(),
    };
    g.set_units(false);
    let mut rest = text;
    while !rest.is_empty() {
        let s = rest.trim_start();
        if s.is_empty() {
            break;
        }
        if let Some(body) = s.strip_prefix('%') {
            let end = body.find('%').unwrap_or(body.len());
            g.extended(&body[..end]);
            rest = body.get(end + 1..).unwrap_or("");
        } else {
            let end = s.find(['*', '%']).unwrap_or(s.len());
            let word: String = s[..end].chars().filter(|c| !c.is_whitespace() || s.starts_with("G04")).collect();
            if word.starts_with("M02") || word.starts_with("M00") {
                break;
            }
            g.word(&word);
            rest = if s[end..].starts_with('*') { &s[end + 1..] } else { &s[end..] };
        }
    }
    (g.objs, g.function, g.skipped)
}

// ---------------------------------------------------------------------------------------------
// Excellon

fn excellon(text: &str) -> (Vec<Obj>, String, usize) {
    let mut function = String::new();
    let mut inch = false;
    // Digit counts before and after the point for coordinates without one (metric 3.3, inch 2.4
    // by default).
    let mut format: Option<(i32, i32)> = None;
    let mut lz = true;
    let mut tools: HashMap<u32, Coord> = HashMap::new();
    let mut tool = 0u32;
    let mut at: (Coord, Coord) = (0, 0);
    let mut objs = Vec::new();
    let mut skipped = 0;
    let mut header = false;
    let mut route: Option<(Coord, Coord)> = None;
    let num = |s: &str, inch: bool, format: Option<(i32, i32)>, lz: bool| -> Coord {
        let unit = if inch { 25_400_000.0 } else { 1_000_000.0 };
        if s.contains('.') {
            return coord_nm(s.parse::<f64>().unwrap_or(0.0) * unit);
        }
        let neg = s.starts_with('-');
        let d = s.trim_start_matches(['-', '+']);
        let (int_places, places) = format.unwrap_or(if inch { (2, 4) } else { (3, 3) });
        let v = if lz {
            // Leading zeros kept: the number is left aligned.
            let total = (int_places + places) as usize;
            let padded = format!("{d:0<total$}");
            padded.parse::<f64>().unwrap_or(0.0) / 10f64.powi(places)
        } else {
            d.parse::<f64>().unwrap_or(0.0) / 10f64.powi(places)
        };
        coord_nm((if neg { -v } else { v }) * unit)
    };
    let coords = |s: &str, at: (Coord, Coord), inch: bool, format: Option<(i32, i32)>, lz: bool| -> (Coord, Coord) {
        let mut p = at;
        let mut rest = s;
        while let Some(c) = rest.chars().next() {
            let start = c.len_utf8();
            let end = rest[start..].find(|ch: char| ch.is_ascii_alphabetic()).map_or(rest.len(), |e| e + start);
            match c {
                'X' => p.0 = num(&rest[start..end], inch, format, lz),
                'Y' => p.1 = num(&rest[start..end], inch, format, lz),
                _ => {}
            }
            rest = &rest[end..];
        }
        p
    };
    for line in text.lines() {
        let l = line.trim();
        if let Some(c) = l.strip_prefix(';') {
            if let Some(f) = c.trim().strip_prefix("#@! TF.FileFunction,") {
                function = f.trim().to_string();
            }
            continue;
        }
        if l.is_empty() {
            continue;
        }
        if l == "M48" {
            header = true;
            continue;
        }
        if l == "%" || l == "M95" {
            header = false;
            continue;
        }
        if l.starts_with("METRIC") || l.starts_with("INCH") {
            inch = l.starts_with("INCH");
            lz = !l.contains("TZ");
            if let Some(f) = l.split(',').find(|f| f.contains('.') && f.chars().all(|c| c == '0' || c == '.')) {
                format = f.split_once('.').map(|(i, d)| (i.len().min(8) as i32, d.len().min(8) as i32));
            }
            continue;
        }
        if l == "M71" {
            inch = false;
            continue;
        }
        if l == "M72" {
            inch = true;
            continue;
        }
        if l.starts_with("FMAT") || l.starts_with("G90") || l.starts_with("G05") || l.starts_with("M30") || l.starts_with("M00") || l.starts_with("ICI") || l.starts_with("VER") {
            continue;
        }
        if let Some(t) = l.strip_prefix('T') {
            let n: String = t.chars().take_while(char::is_ascii_digit).collect();
            let Ok(k) = n.parse::<u32>() else { continue };
            let rest = &t[n.len()..];
            if let Some(ci) = rest.find('C') {
                let d: String = rest[ci + 1..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                let unit = if inch { 25_400_000.0 } else { 1_000_000.0 };
                tools.insert(k, coord_nm(d.parse::<f64>().unwrap_or(0.0) * unit));
            } else if !header {
                tool = k;
            }
            continue;
        }
        if header {
            continue;
        }
        // Routed slots: `G00` moves, `M15` puts the tool down, `G01` cuts to the end, `M16` lifts it.
        if let Some(r) = l.strip_prefix("G00") {
            if !r.is_empty() {
                at = coords(r, at, inch, format, lz);
            }
            route = None;
            continue;
        }
        if l == "M15" {
            route = Some(at);
            continue;
        }
        if l == "M16" {
            route = None;
            continue;
        }
        if let (Some(r), Some(p0)) = (l.strip_prefix("G01"), route) {
            let d = tools.get(&tool).copied().unwrap_or(0);
            let p1 = coords(r, at, inch, format, lz);
            objs.push(Obj { geom: Geom::Stroke { width: d, pts: vec![pt(p0.0, p0.1), pt(p1.0, p1.1)] }, clear: false });
            at = p1;
            route = Some(p1);
            continue;
        }
        if l.starts_with('X') || l.starts_with('Y') {
            let d = tools.get(&tool).copied().unwrap_or(0);
            if let Some((a, b)) = l.split_once("G85") {
                let p0 = coords(a, at, inch, format, lz);
                let p1 = coords(b, p0, inch, format, lz);
                objs.push(Obj { geom: Geom::Stroke { width: d, pts: vec![pt(p0.0, p0.1), pt(p1.0, p1.1)] }, clear: false });
                at = p1;
            } else {
                at = coords(l, at, inch, format, lz);
                objs.push(Obj { geom: Geom::Disc { at: pt(at.0, at.1), d }, clear: false });
            }
            continue;
        }
        skipped += 1;
    }
    (objs, function, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, render};
    use coppercraft_geom::mm;

    fn demo() -> Vec<Layer> {
        let mut v: Vec<Layer> = render(&crate::tests::board(), &Options::default()).iter().filter(|(n, _)| is_fab_file(n)).map(|(n, t)| read_text(n, t)).collect();
        v.sort_by_key(order);
        v
    }

    fn layer<'a>(v: &'a [Layer], suffix: &str) -> &'a Layer {
        v.iter().find(|l| l.name.ends_with(suffix)).unwrap_or_else(|| panic!("no {suffix} in {:?}", v.iter().map(|l| &l.name).collect::<Vec<_>>()))
    }

    /// A small zip can unpack to more than the memory holds, or hold a million files.
    #[test]
    fn a_zip_that_unpacks_to_too_much_is_refused() {
        let write = |name: &str, files: usize, size: usize| {
            let p = std::env::temp_dir().join(format!("coppercraft-{name}-{}.zip", std::process::id()));
            let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
            for i in 0..files {
                z.start_file(format!("out/l{i}.gbr"), zip::write::SimpleFileOptions::default()).unwrap();
                std::io::Write::write_all(&mut z, &vec![b'\n'; size]).unwrap();
            }
            z.finish().unwrap();
            p
        };
        // The limit is for all the files together.
        let p = write("bomb", 2, 2 << 20);
        assert_eq!(unzip_within(&p, |_| true, 4 << 20).unwrap().len(), 2);
        let e = unzip_within(&p, |_| true, 3 << 20).unwrap_err();
        assert!(e.contains("more than 3 MB") && e.contains("unzip it into a folder"), "{e}");
        assert_eq!(unzip_within(&p, |n| n.ends_with("l0.gbr"), 3 << 20).unwrap().len(), 1, "a file that is not read does not count");
        let many = write("many", MAX_ZIPPED_FILES + 1, 0);
        let e = read_path(&many).unwrap_err();
        assert!(e.contains("10001 files") && e.contains("into a folder"), "{e}");
        [p, many].iter().for_each(|p| std::fs::remove_file(p).unwrap());
    }

    #[test]
    fn our_own_files_read_back_whole_and_in_stack_order() {
        let v = demo();
        for l in &v {
            assert_eq!(l.skipped, 0, "{} skipped {} lines", l.name, l.skipped);
        }
        let f = layer(&v, "F_Cu.gbr");
        assert_eq!((f.kind, f.side, f.copper, f.function.as_str()), (Kind::Copper, Side::Top, Some(1), "Copper,L1,Top"));
        assert_eq!((layer(&v, "B_Cu.gbr").kind, layer(&v, "B_Cu.gbr").side), (Kind::Copper, Side::Bottom));
        assert_eq!(layer(&v, "-PTH.drl").kind, Kind::Drill);
        assert_eq!(layer(&v, "Edge_Cuts.gbr").kind, Kind::Profile);
        let names: Vec<&str> = v.iter().map(|l| l.name.rsplit_once('-').map_or("", |n| n.1)).collect();
        let i = |s: &str| names.iter().position(|n| *n == s).unwrap_or(99);
        assert!(i("F_Cu.gbr") < i("B_Cu.gbr") && i("B_Cu.gbr") < i("PTH.drl"), "{names:?}");
    }

    #[test]
    fn copper_comes_back_where_the_board_put_it() {
        let v = demo();
        let f = &layer(&v, "F_Cu.gbr").objs;
        // The track, its width, and both ends.
        assert!(f.iter().any(|o| o.geom == Geom::Stroke { width: mm(0.25), pts: vec![pt(mm(5.0), mm(5.0)), pt(mm(15.0), mm(5.0))] }), "{f:?}");
        // The arc: every flattened point on its 3 mm radius, ends where the arc ends.
        let arc = f.iter().find_map(|o| match &o.geom {
            Geom::Stroke { pts, .. } if pts.len() > 2 && pts.iter().all(|p| (p.distance(pt(mm(20.0), mm(10.0))) - mm(3.0) as f64).abs() < 2_100.0) => Some(pts),
            _ => None,
        });
        let arc = arc.expect("the arc");
        assert_eq!((arc[0], *arc.last().unwrap()), (pt(mm(23.0), mm(10.0)), pt(mm(20.0), mm(13.0))));
        // The via is a 0.8 mm disc; the region comes back dark with its hole empty.
        assert!(f.iter().any(|o| o.geom == Geom::Disc { at: pt(mm(25.0), mm(15.0)), d: mm(0.8) }));
        let l = layer(&v, "F_Cu.gbr");
        assert!(l.dark_at(pt(mm(3.0), mm(1.2))) && !l.dark_at(pt(mm(1.6), mm(1.6))));
        let pth = &layer(&v, "-PTH.drl").objs;
        assert!(pth.contains(&Obj { geom: Geom::Disc { at: pt(mm(25.0), mm(15.0)), d: mm(0.4) }, clear: false }), "{pth:?}");
        assert!(pth.contains(&Obj { geom: Geom::Disc { at: pt(mm(5.0), mm(15.0)), d: mm(0.9) }, clear: false }), "{pth:?}");
        let e = layer(&v, "Edge_Cuts.gbr").extent();
        assert!(e.min.x <= 0 && e.max.x >= mm(30.0) && e.max.y >= mm(20.0), "{e:?}");
    }

    #[test]
    fn other_tools_dialects_read_too() {
        // Inch, leading zeros left out, single quadrant arcs, an outline macro with a variable.
        let g = "%FSLAX24Y24*%%MOIN*%%AMBOX*$3=$1x2*4,1,4,0,0,$3,0,$3,$2,0,$2,0,0,0*%%ADD10C,0.010*%%ADD11BOX,0.05X0.1*%\
                 G74*D10*X10000Y0D02*X20000Y0D01*G02X30000Y10000I10000J0D01*D11*X0Y0D03*M02*";
        let l = read_text("old.GTL", g);
        assert_eq!((l.kind, l.side, l.skipped), (Kind::Copper, Side::Top, 0));
        assert_eq!(l.objs[0].geom, Geom::Stroke { width: 254_000, pts: vec![pt(25_400_000, 0), pt(50_800_000, 0)] });
        let Geom::Stroke { pts, .. } = &l.objs[1].geom else { panic!("{:?}", l.objs[1]) };
        // Clockwise from (2, 0) to (3, 1) about (3, 0): the quarter above and left of the centre.
        assert_eq!(*pts.last().unwrap(), pt(76_200_000, 25_400_000));
        assert!(pts.iter().all(|p| p.x >= 50_800_000 - 10 && p.y >= -10 && p.y <= 25_400_000 + 10), "{pts:?}");
        assert_eq!(l.objs[2].geom, Geom::Poly(vec![pt(0, 0), pt(2_540_000, 0), pt(2_540_000, 2_540_000), pt(0, 2_540_000), pt(0, 0)]));
        // Excellon in inch with leading zeros kept, then decimal coordinates, and a routed slot.
        let d = "M48\nINCH,LZ\nT1C0.0320\nT2C0.040\n%\nT1\nX01Y01\nX015Y-005\nT2\nX0.5Y0.5G85X1.0Y0.5\nM30\n";
        let l = read_text("x.drl", d);
        assert_eq!((l.kind, l.skipped), (Kind::Drill, 0));
        assert_eq!(l.objs[0].geom, Geom::Disc { at: pt(25_400_000, 25_400_000), d: 812_800 });
        assert_eq!(l.objs[1].geom, Geom::Disc { at: pt(38_100_000, -12_700_000), d: 812_800 });
        assert_eq!(l.objs[2].geom, Geom::Stroke { width: 1_016_000, pts: vec![pt(12_700_000, 12_700_000), pt(25_400_000, 12_700_000)] });
    }

    #[test]
    fn legacy_gerber_unit_and_incremental_codes_are_respected() {
        let g = "%FSLAX24Y24*%G70*%ADD10C,0.01*%D10*X10000Y0D03*G71*X10000Y0D03*M02*";
        let l = read_text("old.gbr", g);
        assert_eq!(l.skipped, 0);
        assert_eq!(l.objs, vec![
            Obj { geom: Geom::Disc { at: pt(mm(25.4), 0), d: 254_000 }, clear: false },
            Obj { geom: Geom::Disc { at: pt(mm(1.0), 0), d: 10_000 }, clear: false },
        ]);
        let g = "%FSLAX46Y46*%%MOMM*%%ADD10C,0.1*%G91*D10*X1000000Y0D02*X1000000Y0D01*M02*";
        let l = read_text("old.gbr", g);
        assert_eq!(l.skipped, 0);
        assert_eq!(l.objs, vec![Obj { geom: Geom::Stroke { width: mm(0.1), pts: vec![pt(mm(1.0), 0), pt(mm(2.0), 0)] }, clear: false }]);
    }

    #[test]
    fn protel_and_kicad_inner_copper_names_are_recognised() {
        let g = "%FSLAX46Y46*%%MOMM*%%ADD10C,0.25*%D10*X0Y0D03*M02*";
        for n in 1..=9 {
            assert!(is_fab_file(&format!("board.g{n}")) && is_fab_file(&format!("BOARD.G{n}")), ".g{n}");
        }
        for n in [10, 11, 14, 99, 100] {
            assert!(is_fab_file(&format!("board.g{n}")), ".g{n}");
        }
        for name in ["board-In1_Cu.gbr", "board-In10_Cu.gbr", "BOARD-IN10_CU.GBR", "board-In10.Cu.gbr", "Board2024-In12_Cu.gbr"] {
            assert!(is_fab_file(name), "{name}");
        }
        for (name, copper) in [
            ("board.g1", Some(2)),
            ("board.G9", Some(10)),
            ("board.g10", Some(11)),
            ("BOARD.G12", Some(13)),
            ("board.g30", Some(31)),
            ("board-In1_Cu.gbr", Some(2)),
            ("board-In10_Cu.gbr", Some(11)),
            ("BOARD-IN10_CU.GBR", Some(11)),
            ("board-In10.Cu.gbr", Some(11)),
            ("Board2024-In12_Cu.gbr", Some(13)),
        ] {
            let l = read_text(name, g);
            assert_eq!((l.kind, l.side, l.copper), (Kind::Copper, Side::Inner, copper), "{name}");
        }
        for name in ["board-F_Cu.gbr", "Board2-F.Cu.gbr"] {
            let l = read_text(name, g);
            assert_eq!((l.kind, l.side, l.copper), (Kind::Copper, Side::Top, Some(1)), "{name}");
        }
        for name in ["board-B_Cu.gbr", "Board2-B.Cu.gbr"] {
            let l = read_text(name, g);
            assert_eq!((l.kind, l.side), (Kind::Copper, Side::Bottom), "{name}");
        }
        for name in ["Board2.gbr", "Board10.gbr", "Mini_Cu.gbr"] {
            let l = read_text(name, g);
            assert_eq!((l.kind, l.side, l.copper), (Kind::Other, Side::Both, None), "{name}");
        }
        assert_eq!(read_text("board.GP1", g).kind, Kind::Copper);
        for name in ["board.gp1", "board.GP10", "board.gm1", "board.gm12"] {
            assert!(is_fab_file(name), "{name}");
        }
        for name in ["board.g", "board.g0", "board.gx", "board.g1x", "board.gp", "board.gp0", "board.gm0", "board.gmz", "board.g10.bak"] {
            assert!(!is_fab_file(name), "{name}");
        }
        for name in ["board.g", "board.g0", "board.gx", "board.g1x"] {
            assert_eq!(read_text(name, g).kind, Kind::Other, "{name}");
        }
    }

    #[test]
    fn file_functions_win_over_names_and_altium_stack_order() {
        let body = "%FSLAX46Y46*%%MOMM*%%ADD10C,0.25*%D10*X0Y0D03*M02*";
        let with = |f: &str| format!("%TF.FileFunction,{f}*%{body}");
        let l = read_text("board-In2_Cu.gbr", &with("Copper,L7,Inr"));
        assert_eq!((l.kind, l.side, l.copper), (Kind::Copper, Side::Inner, Some(7)));
        let l = read_text("board.g2", &with("Copper,L7,Inr"));
        assert_eq!((l.kind, l.side, l.copper), (Kind::Copper, Side::Inner, Some(7)));
        let l = read_text("board-B_Cu.gbr", &with("Copper,L1,Top"));
        assert_eq!((l.kind, l.side, l.copper), (Kind::Copper, Side::Top, Some(1)));
        let both = format!("%TF.FileFunction,Copper,L7,Inr*%\nG04 Layer_Physical_Order=4*\n{body}");
        assert_eq!(read_text("board-In2_Cu.gbr", &both).copper, Some(7));
        let altium = format!("G04 Layer_Physical_Order=4*\n{body}");
        assert_eq!(read_text("board.g2", &altium).copper, Some(4));
        assert_eq!(read_text("board-In2_Cu.gbr", &altium).copper, Some(4));
    }

    #[test]
    fn bom_at_start_still_reads_first_aperture() {
        let l = read_text("x.gbr", "\u{FEFF}%ADD10C,0.5*%D10*X0Y0D03*M02*");
        assert_eq!(l.skipped, 0);
        assert_eq!(l.objs, vec![Obj { geom: Geom::Disc { at: pt(0, 0), d: 500_000 }, clear: false }]);
    }

    #[test]
    fn non_ascii_text_does_not_panic() {
        let l = read_text("x.gbr", "%ADD10C,0.5*%D10*éX0Y0D03*M02*");
        assert_eq!(l.skipped, 1);
        assert_eq!(l.objs, vec![Obj { geom: Geom::Disc { at: pt(0, 0), d: 500_000 }, clear: false }]);
        let d = "M48\nMETRIC,LZ,000.\nT1C0.5\n%\nT1\nX1Y1é\nX1Y1G85éX1Y1\nM30\n";
        let l = read_text("x.drl", d);
        assert_eq!(l.objs.len(), 2);
    }

    #[test]
    fn a_huge_macro_vertex_count_is_skipped() {
        let l = read_text("x.gbr", "%AMM*4,1,1000000000,0,0*%%ADD10M*%D10*X0Y0D03*M02*");
        assert_eq!(l.skipped, 1);
        assert!(l.objs.is_empty());
    }

    #[test]
    fn deep_macro_expressions_do_not_overflow_the_stack() {
        let v: HashMap<u32, f64> = HashMap::new();
        assert_eq!(eval(&"(".repeat(100_000), &v), 0.0);
        assert_eq!(eval(&"-".repeat(100_000), &v), 0.0);
        assert_eq!(eval(&"+".repeat(100_000), &v), 0.0);
    }

    #[test]
    fn a_drill_without_x2_leaves_its_function_empty_and_reads_plating_from_its_name() {
        let d = "M48\nMETRIC\nT1C1.0\n%\nT1\nX0Y0\nM30\n";
        let l = read_text("board-NPTH.drl", d);
        assert_eq!((l.kind, l.function.as_str()), (Kind::Drill, ""));
        assert!(l.non_plated());
        let l = read_text("board-PTH.drl", d);
        assert_eq!(l.function, "");
        assert!(!l.non_plated());
        assert_eq!(read_text("board.tap", d).kind, Kind::Drill);
    }

    #[test]
    fn excellon_format_width_sets_the_implied_point() {
        let d = "M48\nMETRIC,LZ,0000.000\nT1C0.5\n%\nT1\nX0001Y0001\nM30\n";
        assert_eq!(read_text("x.drl", d).objs, vec![Obj { geom: Geom::Disc { at: pt(mm(1.0), mm(1.0)), d: mm(0.5) }, clear: false }]);
        let d = "M48\nINCH,LZ,000.0000\nT1C0.02\n%\nT1\nX001Y001\nM30\n";
        assert_eq!(read_text("x.drl", d).objs, vec![Obj { geom: Geom::Disc { at: pt(mm(25.4), mm(25.4)), d: mm(0.508) }, clear: false }]);
    }

    #[test]
    fn a_huge_drill_decimal_count_is_capped() {
        let line = format!("METRIC,LZ,000.{}", "0".repeat(400));
        let d = format!("M48\n{line}\nT1C0.5\n%\nT1\nX1000Y1000\nM30\n");
        let l = read_text("x.drl", &d);
        assert_eq!(l.objs, vec![Obj { geom: Geom::Disc { at: pt(100_000_000, 100_000_000), d: 500_000 }, clear: false }]);
    }

    #[test]
    fn huge_coordinates_become_zero() {
        let g = format!("%FSLAX46Y46*%%MOMM*%%ADD10C,0.5*%D10*X1{}.0Y0D03*M02*", "0".repeat(300));
        let l = read_text("x.gbr", &g);
        assert_eq!(l.objs, vec![Obj { geom: Geom::Disc { at: pt(0, 0), d: 500_000 }, clear: false }]);
        let d = format!("M48\nMETRIC,TZ\nT1C0.5\n%\nT1\nX1{}.0Y1{}.0\nM30\n", "0".repeat(300), "0".repeat(300));
        let l = read_text("x.drl", &d);
        assert_eq!(l.objs, vec![Obj { geom: Geom::Disc { at: pt(0, 0), d: 500_000 }, clear: false }]);
    }

    #[test]
    fn truncated_or_corrupt_text_never_panics() {
        let g = "%FSLAX24Y24*%\n%MOMM*%\n%ADD10C,0.5*%\nD10*\nX10000Y20000D03*\nM02*\n";
        let d = "M48\nMETRIC,LZ,000.0\nT1C0.5\n%\nT1\nX1000Y2000\nM30\n";
        for (name, text) in [("x.gbr", g), ("x.drl", d)] {
            for i in 0..=text.len() {
                if text.is_char_boundary(i) {
                    let _ = read_text(name, &text[..i]);
                }
            }
            for (i, c) in text.char_indices() {
                let bad = format!("{}\u{FFFD}{}", &text[..i], &text[i + c.len_utf8()..]);
                let _ = read_text(name, &bad);
            }
        }
    }
}
