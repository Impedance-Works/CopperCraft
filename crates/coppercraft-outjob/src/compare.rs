//! Comparing two sets of output files (ours and a reference, for example Altium's own): PDF
//! pages as pixels, Gerber and drill files as shapes, attributes and apertures, BOM and
//! pick-and-place CSV as rows, netlists as nets. A report holds only counts and pass/fail, never
//! names, values or pictures from the files, so it is safe to run on private test designs.

use coppercraft_gerber::read::{Geom, Kind, Layer, Obj, X2, read_text_with_x2};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::point::IntPoint;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

/// One finished check: what it compared (generic labels only), the counts, and whether it passed.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Check {
    /// `pdf`, `gerber`, `drill`, `csv`, `netlist` or `files`.
    pub kind: &'static str,
    /// A generic label: `page 2 of pdf 1`, `Copper,L1,Top`, `csv 1`. Never a design name.
    pub item: String,
    /// The counts, in words.
    pub detail: String,
    pub ok: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub checks: Vec<Check>,
}

impl Report {
    pub fn passed(&self) -> bool {
        !self.checks.is_empty() && self.checks.iter().all(|c| c.ok)
    }
    fn add(&mut self, kind: &'static str, item: impl Into<String>, detail: impl Into<String>, ok: bool) {
        self.checks.push(Check { kind, item: item.into(), detail: detail.into(), ok });
    }
    /// The report as lines for a terminal.
    pub fn text(&self) -> String {
        let mut s = String::new();
        for c in &self.checks {
            s.push_str(&format!("{} {:<8} {:<28} {}\n", if c.ok { "PASS" } else { "FAIL" }, c.kind, c.item, c.detail));
        }
        let bad = self.checks.iter().filter(|c| !c.ok).count();
        s.push_str(&format!("{} checks, {} failed: {}\n", self.checks.len(), bad, if self.passed() { "PASS" } else { "FAIL" }));
        s
    }
}

/// How strict the comparison is.
#[derive(Debug, Clone, Copy)]
pub struct Tolerance {
    /// Gerber XOR area allowed, in square millimetres (arc flattening noise).
    pub xor_mm2: f64,
    /// Rasterising resolution for PDFs.
    pub dpi: u32,
    /// Grey levels two pixels may differ by and still match.
    pub grey: u8,
}

impl Default for Tolerance {
    fn default() -> Self {
        Tolerance { xor_mm2: 1e-4, dpi: 300, grey: 32 }
    }
}

/// A file with its path relative to the folder it came from.
struct File {
    rel: String,
    bytes: Vec<u8>,
}

/// Every file under `dir`, with the contents of zip files listed as if they were folders.
fn files(dir: &Path) -> Result<Vec<File>, String> {
    fn walk(d: &Path, root: &Path, out: &mut Vec<File>) -> Result<(), String> {
        let mut entries: Vec<_> = std::fs::read_dir(d).map_err(|_| "cannot open directory")?
            .map(|entry| entry.map(|entry| entry.path()).map_err(|_| "cannot read directory entry"))
            .collect::<Result<_, _>>()?;
        entries.sort();
        for p in entries {
            let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().to_string();
            if p.is_dir() {
                walk(&p, root, out)?;
            } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
                let unzipped = coppercraft_gerber::read::unzip(&p, |_| true).map_err(|e| format!("cannot read a ZIP archive: {e}"))?;
                out.extend(unzipped.into_iter().map(|(name, bytes)| File { rel: format!("{rel}/{name}"), bytes }));
            } else {
                out.push(File { rel, bytes: std::fs::read(&p).map_err(|_| "cannot read file")? });
            }
        }
        Ok(())
    }
    if !dir.is_dir() {
        return Err("not a folder".into());
    }
    let mut out = vec![];
    walk(dir, dir, &mut out)?;
    Ok(out)
}

fn ext(f: &File) -> String {
    Path::new(&f.rel).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn base(f: &File) -> String {
    Path::new(&f.rel).file_name().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// Pair files of one family: the same file name first, then what is left in order.
fn pair<'a>(a: &[&'a File], b: &[&'a File]) -> (Vec<(&'a File, &'a File)>, usize, usize) {
    let mut left: Vec<&File> = b.to_vec();
    let mut out = vec![];
    let mut rest = vec![];
    for f in a {
        match left.iter().position(|g| base(g) == base(f)) {
            Some(i) => out.push((*f, left.remove(i))),
            None => rest.push(*f),
        }
    }
    let n = rest.len().min(left.len());
    for (f, g) in rest.iter().zip(left.iter()) {
        out.push((*f, *g));
    }
    (out, rest.len() - n, left.len() - n)
}

/// Compare two folders. Returns an error only when a folder cannot be read; differences are in
/// the report.
pub fn compare(ours: &Path, reference: &Path, tol: Tolerance) -> Result<Report, String> {
    let a = files(ours).map_err(|error| format!("ours: {error}"))?;
    let b = files(reference).map_err(|error| format!("reference: {error}"))?;
    Ok(compare_files(&a, &b, tol))
}

fn compare_files(a: &[File], b: &[File], tol: Tolerance) -> Report {
    let mut rep = Report::default();
    fn family(v: &[File], pick: fn(&File) -> bool) -> Vec<&File> {
        v.iter().filter(|f| pick(f)).collect()
    }
    type Pick = (&'static str, fn(&File) -> bool);
    let picks: [Pick; 3] = [("pdf", |f| ext(f) == "pdf"), ("csv", |f| ext(f) == "csv"), ("netlist", |f| ext(f) == "net")];
    for (kind, pick) in picks {
        let (fa, fb) = (family(a, pick), family(b, pick));
        let (pairs, only_a, only_b) = pair(&fa, &fb);
        if only_a + only_b > 0 {
            rep.add("files", kind, format!("{only_a} only in ours, {only_b} only in the reference"), false);
        }
        for (i, (x, y)) in pairs.iter().enumerate() {
            let item = format!("{kind} {}", i + 1);
            match kind {
                "pdf" => pdf(&mut rep, &item, &x.bytes, &y.bytes, tol),
                "csv" => csv(&mut rep, &item, &x.bytes, &y.bytes),
                _ => netlist(&mut rep, &item, &x.bytes, &y.bytes),
            }
        }
    }
    fabs(&mut rep, a, b, tol);
    if rep.checks.is_empty() {
        rep.add("files", "nothing to compare", "no PDF, Gerber, drill, CSV or netlist files in the folders", false);
    }
    rep
}

// ---------------------------------------------------------------------------------------------
// PDF

/// A grey page: width, height, pixels.
struct Gray(usize, usize, Vec<u8>);

fn pgm(bytes: &[u8]) -> Option<Gray> {
    let mut at = 0;
    let mut token = || -> Option<&[u8]> {
        loop {
            while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
                at += 1;
            }
            if bytes.get(at) != Some(&b'#') {
                break;
            }
            while bytes.get(at).is_some_and(|&byte| byte != b'\n') {
                at += 1;
            }
        }
        let start = at;
        while bytes.get(at).is_some_and(|&byte| !byte.is_ascii_whitespace() && byte != b'#') {
            at += 1;
        }
        (at > start).then(|| &bytes[start..at])
    };
    if token()? != b"P5" {
        return None;
    }
    let width = std::str::from_utf8(token()?).ok()?.parse::<usize>().ok()?;
    let height = std::str::from_utf8(token()?).ok()?.parse::<usize>().ok()?;
    if token()? != b"255" || width == 0 || height == 0 {
        return None;
    }
    // Only consume the header separator. The first pixel can itself be whitespace.
    if !bytes.get(at)?.is_ascii_whitespace() {
        return None;
    }
    let pixels = bytes.get(at + 1..)?;
    (pixels.len() == width.checked_mul(height)?).then(|| Gray(width, height, pixels.to_vec()))
}

fn raster_pages(dir: &Path, expected_count: usize) -> Result<Vec<Gray>, String> {
    let entries = std::fs::read_dir(dir).map_err(|_| "could not list raster pages")?;
    let mut pages = Vec::new();
    for entry in entries {
        let path = entry.map_err(|_| "could not read a raster directory entry")?.path();
        if !path.extension().is_some_and(|ext| ext == "pgm") {
            continue;
        }
        let number = path.file_stem().and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix("p-")).and_then(|name| name.parse::<usize>().ok())
            .ok_or("unexpected raster page name")?;
        pages.push((number, path));
    }
    if pages.is_empty() {
        return Err("PDF produced no raster pages".into());
    }
    pages.sort_unstable_by_key(|(number, _)| *number);
    let images: Vec<Gray> = pages.into_iter().enumerate().map(|(index, (number, path))| {
        let expected = index + 1;
        if number != expected {
            return Err(format!("PDF raster page {expected} is missing or duplicated"));
        }
        let bytes = std::fs::read(path).map_err(|_| format!("could not read PDF raster page {number}"))?;
        pgm(&bytes).ok_or_else(|| format!("malformed PDF raster page {number}"))
    }).collect::<Result<_, _>>()?;
    if images.len() != expected_count {
        return Err(format!("PDF raster contains {} pages; expected {expected_count}", images.len()));
    }
    Ok(images)
}

/// Rasterise every page of a PDF with poppler's `pdftoppm`.
fn rasterise(pdf: &[u8], dpi: u32) -> Result<Vec<Gray>, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);
    let dir = loop {
        let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("coppercraft-compare-{}-{sequence}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => break path,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("could not create a PDF raster directory".into()),
        }
    };
    let result = (|| {
        let input = dir.join("in.pdf");
        std::fs::write(&input, pdf).map_err(|_| "could not write the PDF for rasterisation")?;
        let info = std::process::Command::new("pdfinfo").env("LC_ALL", "C").arg(&input).output()
            .map_err(|_| "could not run pdfinfo (poppler)")?;
        if !info.status.success() {
            return Err("pdfinfo could not read the PDF".into());
        }
        let expected = String::from_utf8_lossy(&info.stdout).lines()
            .find_map(|line| line.strip_prefix("Pages:")?.trim().parse::<usize>().ok())
            .filter(|&pages| pages > 0).ok_or("PDF page count is missing or zero")?;
        let output = std::process::Command::new("pdftoppm").args(["-r", &dpi.to_string(), "-gray"])
            .arg(input).arg(dir.join("p")).output()
            .map_err(|error| if error.kind() == std::io::ErrorKind::NotFound {
                "pdftoppm (poppler) is not installed; PDF comparison needs it"
            } else {
                "could not run pdftoppm"
            })?;
        if !output.status.success() {
            return Err("pdftoppm could not read the PDF".into());
        }
        raster_pages(&dir, expected)
    })();
    let _ = std::fs::remove_dir_all(dir);
    result
}

/// Pixels of `a` that no pixel of `b` within one pixel matches (to `grey` levels): an
/// anti-aliasing fringe is not a difference.
fn differing(a: &Gray, b: &Gray, grey: u8) -> usize {
    let mut n = 0;
    let at = |g: &Gray, x: isize, y: isize| -> Option<u8> { (x >= 0 && y >= 0 && (x as usize) < g.0 && (y as usize) < g.1).then(|| g.2[y as usize * g.0 + x as usize]) };
    for y in 0..a.1 {
        for x in 0..a.0 {
            let v = a.2[y * a.0 + x];
            if v.abs_diff(b.2[y * b.0 + x]) <= grey {
                continue;
            }
            let near = (-1..=1).any(|dy| (-1..=1).any(|dx| at(b, x as isize + dx, y as isize + dy).is_some_and(|w| w.abs_diff(v) <= grey)));
            if !near {
                n += 1;
            }
        }
    }
    n
}

fn pdf(rep: &mut Report, item: &str, ours: &[u8], reference: &[u8], tol: Tolerance) {
    let (x, y) = match (rasterise(ours, tol.dpi), rasterise(reference, tol.dpi)) {
        (Ok(x), Ok(y)) => (x, y),
        (Err(e), _) | (_, Err(e)) => return rep.add("pdf", item, e, false),
    };
    rep.add("pdf", item, format!("pages {} / {}", x.len(), y.len()), x.len() == y.len());
    for (i, (p, q)) in x.iter().zip(&y).enumerate() {
        let label = format!("{item} page {}", i + 1);
        if (p.0, p.1) != (q.0, q.1) {
            rep.add("pdf", label, format!("size {}x{} px / {}x{} px", p.0, p.1, q.0, q.1), false);
            continue;
        }
        let d = differing(p, q, tol.grey).max(differing(q, p, tol.grey));
        rep.add("pdf", label, format!("{}x{} px at {} dpi, {d} differing px", p.0, p.1, tol.dpi), d == 0);
    }
}

// ---------------------------------------------------------------------------------------------
// Gerber and drill

type Ring = Vec<IntPoint<i64>>;

fn ccw(mut r: Ring) -> Ring {
    let a: f64 = (0..r.len()).map(|i| {
        let (p, q) = (r[i], r[(i + 1) % r.len()]);
        p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64
    }).sum();
    if a < 0.0 {
        r.reverse();
    }
    r
}

fn disc(x: i64, y: i64, d: i64) -> Ring {
    const N: usize = 64;
    (0..N).map(|i| {
        let t = std::f64::consts::TAU * i as f64 / N as f64;
        IntPoint::new(x + (t.cos() * d as f64 / 2.0).round() as i64, y + (t.sin() * d as f64 / 2.0).round() as i64)
    }).collect()
}

/// The rings one object paints.
fn rings(g: &Geom) -> Vec<Ring> {
    match g {
        Geom::Disc { at, d } => vec![disc(at.x, at.y, *d)],
        Geom::Poly(p) => vec![ccw(p.iter().map(|p| IntPoint::new(p.x, p.y)).collect())],
        Geom::Stroke { width, pts } => {
            let mut out: Vec<Ring> = pts.iter().map(|p| disc(p.x, p.y, *width)).collect();
            for w in pts.windows(2) {
                let (dx, dy) = ((w[1].x - w[0].x) as f64, (w[1].y - w[0].y) as f64);
                let l = dx.hypot(dy);
                if l == 0.0 {
                    continue;
                }
                let (nx, ny) = (-dy / l * *width as f64 / 2.0, dx / l * *width as f64 / 2.0);
                let c = |p: coppercraft_geom::Point, s: f64| IntPoint::new(p.x + (nx * s).round() as i64, p.y + (ny * s).round() as i64);
                out.push(ccw(vec![c(w[0], 1.0), c(w[1], 1.0), c(w[1], -1.0), c(w[0], -1.0)]));
            }
            out
        }
    }
}

type Shapes = Vec<Vec<Ring>>;

fn run(rule: OverlayRule, subject: &[Ring], clip: &[Ring]) -> Shapes {
    let mut o: Overlay<i64> = Overlay::new(subject.len() + clip.len());
    subject.iter().for_each(|r| o.add_contour(r, ShapeType::Subject));
    clip.iter().for_each(|r| o.add_contour(r, ShapeType::Clip));
    o.overlay(rule, FillRule::NonZero)
}

fn flat(s: &Shapes) -> Vec<Ring> {
    s.iter().flatten().cloned().collect()
}

/// What the layer leaves dark: objects applied in order, a clear one erasing what came before.
fn image(l: &Layer) -> Shapes {
    let mut acc: Shapes = vec![];
    let mut i = 0;
    while i < l.objs.len() {
        let clear = l.objs[i].clear;
        let mut batch: Vec<Ring> = vec![];
        while i < l.objs.len() && l.objs[i].clear == clear {
            batch.extend(rings(&l.objs[i].geom));
            i += 1;
        }
        acc = run(if clear { OverlayRule::Difference } else { OverlayRule::Union }, &flat(&acc), &batch);
    }
    acc
}

fn area(s: &Shapes) -> f64 {
    let ring = |r: &Ring| -> f64 { ((0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])).map(|(p, q)| p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64).sum::<f64>() / 2.0).abs() };
    s.iter().map(|sh| sh.iter().enumerate().map(|(i, r)| if i == 0 { ring(r) } else { -ring(r) }).sum::<f64>()).sum()
}

/// The XOR with its five largest pieces, as `(x, y) area` in millimetres, so a mismatch can be found.
fn xor_where(a: &[Ring], b: &[Ring]) -> (f64, String) {
    let x = run(OverlayRule::Xor, a, b);
    let mut pieces: Vec<(f64, f64, f64)> = x.iter().map(|sh| {
        let (lo, hi) = sh[0].iter().fold(((i64::MAX, i64::MAX), (i64::MIN, i64::MIN)), |(lo, hi), p| ((lo.0.min(p.x), lo.1.min(p.y)), (hi.0.max(p.x), hi.1.max(p.y))));
        (area(&vec![sh.clone()]) / 1e12, (lo.0 + hi.0) as f64 / 2e6, (lo.1 + hi.1) as f64 / 2e6)
    }).collect();
    pieces.sort_by(|p, q| q.0.total_cmp(&p.0));
    let top: Vec<String> = pieces.iter().take(5).map(|(a, x, y)| format!("({x:.2}, {y:.2}) {a:.2}")).collect();
    (area(&x) / 1e12, if top.is_empty() { String::new() } else { format!(", largest at {}", top.join(", ")) })
}

/// The inside of the board as shapes, each board's outer ring then its cutouts: every closed loop
/// of the outline strokes, filled even-odd, less the strokes, so a panel keeps each of its boards
/// and a cutout inside a board stays open. Empty when no loop closes.
fn board_shapes(profile: &Layer) -> Shapes {
    let strokes = image(profile);
    let inside = strokes.iter().flat_map(|sh| sh.iter().skip(1)).fold(Vec::new(), |acc, r| flat(&run(OverlayRule::Xor, &acc, &[ccw(r.clone())])));
    run(OverlayRule::Difference, &inside, &flat(&strokes))
}

/// Turn each negative copper layer (Altium's internal planes) into a positive one for drawing:
/// the board, from the first outline layer (or the layer's own extent), with what the file draws
/// erased from it.
pub fn positive(layers: &mut [Layer]) {
    let board = layers.iter().find(|l| l.kind == Kind::Profile).map(board_shapes).unwrap_or_default();
    for l in layers.iter_mut() {
        positive_on(l, &board);
    }
}

/// Whether a layer is a negative copper plane, which [`positive_on`] turns into copper.
fn is_plane(l: &Layer) -> bool {
    l.negative && l.kind == Kind::Copper
}

/// [`positive`] for one layer against a board: every board of a panel, each with its cutouts
/// erased, then what the file draws erased; without a board, the layer's own extent.
fn positive_on(l: &mut Layer, board: &Shapes) {
    if !is_plane(l) {
        return;
    }
    let poly = |r: &Ring, clear: bool| Obj { geom: Geom::Poly(r.iter().map(|p| coppercraft_geom::pt(p.x, p.y)).collect()), clear };
    let mut base: Vec<Obj> = board.iter().flat_map(|sh| sh.iter().enumerate().map(|(i, r)| poly(r, i > 0))).collect();
    if base.is_empty() {
        let e = l.extent();
        if e.is_empty() {
            return;
        }
        base.push(Obj { geom: Geom::Poly(vec![e.min, coppercraft_geom::pt(e.max.x, e.min.y), e.max, coppercraft_geom::pt(e.min.x, e.max.y)]), clear: false });
    }
    let objs = std::mem::take(&mut l.objs).into_iter().map(|o| Obj { clear: !o.clear, ..o });
    l.objs = base.into_iter().chain(objs).collect();
    l.negative = false;
}

/// Hits and slots of a drill layer, rounded to a micron, sorted.
fn holes(l: &Layer) -> Vec<(i64, i64, i64, i64, i64)> {
    let u = |v: i64| (v as f64 / 1000.0).round() as i64;
    let mut out: Vec<_> = l.objs.iter().filter_map(|o| match &o.geom {
        Geom::Disc { at, d } => Some((u(at.x), u(at.y), u(*d), u(at.x), u(at.y))),
        Geom::Stroke { width, pts } if pts.len() >= 2 => {
            let (p, q) = (pts[0], pts[pts.len() - 1]);
            Some((u(p.x), u(p.y), u(*width), u(q.x), u(q.y)))
        }
        _ => None,
    }).collect();
    out.sort();
    out
}

/// The multiset difference size of two sorted lists.
fn unmatched<T: Ord>(a: &[T], b: &[T]) -> usize {
    let (mut i, mut j, mut n) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Equal => (i, j) = (i + 1, j + 1),
            std::cmp::Ordering::Less => (i, n) = (i + 1, n + 1),
            std::cmp::Ordering::Greater => (j, n) = (j + 1, n + 1),
        }
    }
    n + (a.len() - i) + (b.len() - j)
}

type Attributes = BTreeMap<String, String>;

fn aperture_attributes(x2: &X2) -> Vec<(String, &Attributes)> {
    let mut definitions: Vec<_> = x2.apertures.iter().map(|(definition, attrs)| {
        let (shape, args) = definition.split_once(',').unwrap_or((definition, ""));
        let nums: Vec<String> = args.split('X').map(|n| n.parse::<f64>().map_or(n.to_string(), |v| format!("{v:.6}"))).collect();
        (format!("{shape},{}", nums.join("X")), attrs)
    }).collect();
    definitions.sort();
    definitions
}

fn file_attributes(x2: &X2) -> Vec<(&str, &str)> {
    x2.file.iter().filter(|(name, _)| !matches!(name.as_str(), ".GenerationSoftware" | ".CreationDate" | ".ProjectId" | ".MD5"))
        .map(|(name, value)| (name.as_str(), value.as_str())).collect()
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum ObjectGeometry {
    Disc(i64, i64, i64),
    Stroke(i64, Vec<(i64, i64)>),
    Polygon(Vec<(i64, i64)>),
}

fn object_attributes<'a>(layer: &Layer, x2: &'a X2) -> Vec<(bool, ObjectGeometry, &'a Attributes)> {
    let pairs = |points: &[coppercraft_geom::Point]| points.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>();
    let mut records: Vec<_> = x2.objects.iter().map(|(index, attrs)| {
        let obj = &layer.objs[*index];
        let geometry = match &obj.geom {
            Geom::Disc { at, d } => ObjectGeometry::Disc(at.x, at.y, *d),
            Geom::Stroke { width, pts } => {
                let points = pairs(pts);
                let reverse = points.iter().rev().copied().collect::<Vec<_>>();
                ObjectGeometry::Stroke(*width, points.min(reverse))
            }
            Geom::Poly(pts) => {
                let mut points = pairs(pts);
                if points.len() > 1 && points.first() == points.last() {
                    points.pop();
                }
                if let Some((index, _)) = points.iter().enumerate().min_by_key(|(_, point)| **point) {
                    points.rotate_left(index);
                }
                let mut reverse = points.clone();
                if let Some((_, tail)) = reverse.split_first_mut() {
                    tail.reverse();
                }
                ObjectGeometry::Polygon(points.min(reverse))
            }
        };
        (obj.clear, geometry, attrs)
    }).collect();
    records.sort();
    records
}

fn fabs(rep: &mut Report, a: &[File], b: &[File], tol: Tolerance) {
    let load = |v: &[File]| -> Vec<(String, X2, Layer)> {
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        v.iter().filter(|f| coppercraft_gerber::read::is_fab_file(&base(f))).map(|f| {
            let text = String::from_utf8_lossy(&f.bytes).into_owned();
            let (l, x2) = read_text_with_x2(&f.rel, &text);
            let mut key = format!("{:?} {:?} {:?}{}", l.kind, l.side, l.copper, if l.non_plated() { " NonPlated" } else { "" });
            // Each blind or buried span is a layer of its own.
            if l.function.contains("Blind") || l.function.contains("Buried") {
                key = format!("{key} {}", l.function);
            }
            let n = seen.entry(key.clone()).or_default();
            *n += 1;
            if *n > 1 {
                key = format!("{key} #{n}");
            }
            (key, x2, l)
        }).collect()
    };
    let (la, lb) = (load(a), load(b));
    // A negative layer is read against the board outline, ours first, else the reference's.
    // Both sides are drawn as the Gerber viewer draws them ([`positive_on`]).
    let board = la.iter().chain(&lb).find(|t| t.2.kind == Kind::Profile).map(|t| board_shapes(&t.2)).unwrap_or_default();
    let shown = |l: &Layer| {
        let mut p = l.clone();
        positive_on(&mut p, &board);
        flat(&image(&p))
    };
    let mut left: Vec<_> = lb.iter().collect();
    for (key, ta, x) in &la {
        let Some(i) = left.iter().position(|(k, ..)| k == key) else {
            rep.add(if x.kind == Kind::Drill { "drill" } else { "gerber" }, key.clone(), "no such layer in the reference", false);
            continue;
        };
        let (_, tb, y) = left.remove(i);
        if x.skipped != 0 || y.skipped != 0 {
            let kind = if x.kind == Kind::Drill { "drill" } else { "gerber" };
            rep.add(kind, key.clone(), format!("unsupported operations {} / {}", x.skipped, y.skipped), false);
            continue;
        }
        if x.kind == Kind::Drill {
            let (ha, hb) = (holes(x), holes(y));
            let d = unmatched(&ha, &hb);
            let tools = |h: &[(i64, i64, i64, i64, i64)]| -> Vec<i64> { let mut t: Vec<i64> = h.iter().map(|x| x.2).collect(); t.dedup_by(|a, b| a == b); t.sort(); t.dedup(); t };
            let (tx, ty) = (tools(&ha), tools(&hb));
            rep.add("drill", key.clone(), format!("holes {} / {}, unmatched {d}, tool sizes {} / {}", ha.len(), hb.len(), tx.len(), ty.len()), d == 0 && tx == ty);
            continue;
        }
        if (is_plane(x) || is_plane(y)) && board.is_empty() {
            rep.add("gerber", key.clone(), "a negative plane is read as the board less what it draws, and neither side has a board outline (profile layer) with a closed loop: export the outline layer with the planes", false);
            continue;
        }
        let (xor, at) = xor_where(&shown(x), &shown(y));
        let (pa, pb) = (aperture_attributes(ta), aperture_attributes(tb));
        let ad = unmatched(&pa, &pb);
        let fd = unmatched(&file_attributes(ta), &file_attributes(tb));
        let (oa, ob) = (object_attributes(x, ta), object_attributes(y, tb));
        let od = unmatched(&oa, &ob);
        rep.add("gerber", key.clone(), format!("XOR {xor:.6} mm2, apertures with attributes {} / {} (unmatched {ad}), file attributes unmatched {fd}, attributed objects {} / {} (unmatched {od}){at}", pa.len(), pb.len(), oa.len(), ob.len()), xor <= tol.xor_mm2 && ad == 0 && fd == 0 && od == 0);
    }
    for (key, _, x) in left {
        rep.add(if x.kind == Kind::Drill { "drill" } else { "gerber" }, key.clone(), "no such layer in ours", false);
    }
}

// ---------------------------------------------------------------------------------------------
// CSV and netlists

/// Parse CSV with quoted fields, retaining explicitly empty records.
fn csv_rows(bytes: &[u8]) -> Result<Vec<Vec<String>>, &'static str> {
    #[derive(Clone, Copy, PartialEq)]
    enum Field { Start, Bare, Quoted, Closed }

    let text = std::str::from_utf8(bytes).map_err(|_| "CSV is not UTF-8")?;
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut field = Field::Start;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(character) = chars.next() {
        match (field, character) {
            (Field::Quoted, '"') if chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            (Field::Quoted, '"') => field = Field::Closed,
            (Field::Quoted, character) => cell.push(character),
            (Field::Start, '"') => field = Field::Quoted,
            (_, ',') => {
                row.push(std::mem::take(&mut cell));
                field = Field::Start;
            }
            (_, '\r' | '\n') => {
                if character == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                if field != Field::Start || !row.is_empty() {
                    row.push(std::mem::take(&mut cell));
                    rows.push(std::mem::take(&mut row));
                }
                field = Field::Start;
            }
            (Field::Closed, _) | (Field::Bare, '"') => return Err("malformed CSV quoted field"),
            (_, character) => {
                cell.push(character);
                field = Field::Bare;
            }
        }
    }
    if field == Field::Quoted {
        return Err("unterminated CSV quoted field");
    }
    if field != Field::Start || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    Ok(rows)
}

fn csv(rep: &mut Report, item: &str, ours: &[u8], reference: &[u8]) {
    let (a, b) = match (csv_rows(ours), csv_rows(reference)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(error), _) => return rep.add("csv", item, format!("ours: {error}"), false),
        (_, Err(error)) => return rep.add("csv", item, format!("reference: {error}"), false),
    };
    let a_cols = a.iter().map(Vec::len).max().unwrap_or(0);
    let b_cols = b.iter().map(Vec::len).max().unwrap_or(0);
    let cols = a_cols.max(b_cols);
    let mut per = vec![0usize; cols];
    for (r, s) in a.iter().zip(&b) {
        for (c, n) in per.iter_mut().enumerate() {
            if r.get(c) != s.get(c) {
                *n += 1;
            }
        }
    }
    let headers = a.first() == b.first();
    let diffs: Vec<String> = per.iter().enumerate().filter(|(_, n)| **n > 0).map(|(c, n)| format!("column {}: {n}", c + 1)).collect();
    let (mut sa, mut sb) = (a.clone(), b.clone());
    sa.sort();
    sb.sort();
    let order = !diffs.is_empty() && a.len() == b.len() && sa == sb;
    let detail = format!("rows {} / {}, columns {} / {}, headers {}, differing cells [{}]{}", a.len(), b.len(), a_cols, b_cols, if headers { "equal" } else { "differ" }, diffs.join(", "), if order { ", same rows in a different order" } else { "" });
    rep.add("csv", item, detail, a.len() == b.len() && headers && diffs.is_empty());
}

/// Protel 2 netlist net names and sorted connections. Component records are skipped.
fn protel_nets(bytes: &[u8]) -> Option<Vec<(String, Vec<String>)>> {
    let mut nets = vec![];
    let mut lines = std::str::from_utf8(bytes).ok()?.trim_start_matches('\u{feff}').lines().map(str::trim);
    while let Some(line) = lines.next() {
        let close = match line {
            "" => continue,
            "[" => "]",
            "(" => ")",
            _ => return None,
        };
        let mut records = Vec::new();
        loop {
            let line = lines.next()?;
            if line == close {
                break;
            }
            if matches!(line, "[" | "]" | "(" | ")") {
                return None;
            }
            records.push(line);
        }
        if close == ")" {
            let (name, pins) = records.split_first()?;
            if name.is_empty() {
                return None;
            }
            let mut pins: Vec<String> = pins.iter().filter_map(|pin| pin.split_whitespace().next().map(str::to_string)).collect();
            pins.sort();
            nets.push((name.to_string(), pins));
        }
    }
    nets.sort();
    Some(nets)
}

fn netlist(rep: &mut Report, item: &str, ours: &[u8], reference: &[u8]) {
    let (Some(a), Some(b)) = (protel_nets(ours), protel_nets(reference)) else {
        rep.add("netlist", item, "malformed Protel netlist", false);
        return;
    };
    let d = unmatched(&a, &b);
    let pins = |n: &[(String, Vec<String>)]| n.iter().map(|x| x.1.len()).sum::<usize>();
    rep.add("netlist", item, format!("nets {} / {}, pin connections {} / {}, unmatched nets {d}", a.len(), b.len(), pins(&a), pins(&b)), d == 0 && !a.is_empty());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn led() -> (coppercraft_model::Project, std::path::PathBuf) {
        let mut s = coppercraft_engine::session();
        s.run_script(&serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap()).unwrap();
        let d = std::env::temp_dir().join(format!("coppercraft-compare-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        (s.project, d)
    }

    fn make(p: &coppercraft_model::Project, dir: &Path) {
        let rep = crate::run(&crate::OutJob::default_fab(&p.name), p, 0, dir, None).unwrap();
        assert!(!rep.outputs.is_empty());
    }

    /// Whether this computer can compare PDFs.
    fn poppler() -> bool {
        ["pdfinfo", "pdftoppm"].iter().all(|program| std::process::Command::new(program).arg("-v").output().is_ok())
    }

    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            let t = to.join(e.file_name());
            if e.path().is_dir() { copy(&e.path(), &t) } else { std::fs::write(t, std::fs::read(e.path()).unwrap()).unwrap() }
        }
    }

    #[test]
    fn the_led_board_matches_itself_and_a_changed_copy_fails() {
        if !poppler() {
            coppercraft_skips::skip("the_led_board_matches_itself_and_a_changed_copy_fails", "poppler");
        }
        let (p, d) = led();
        let (a, b) = (d.join("a"), d.join("b"));
        make(&p, &a);
        copy(&a, &b);
        let rep = compare(&a, &b, Tolerance::default()).unwrap();
        assert!(rep.checks.iter().all(|c| c.ok || (c.kind == "pdf" && !poppler())), "{}", rep.text());
        assert!(rep.checks.iter().any(|c| c.kind == "gerber") && rep.checks.iter().any(|c| c.kind == "drill") && rep.checks.iter().any(|c| c.kind == "csv"), "{}", rep.text());
        assert!(rep.checks.iter().all(|c| !c.item.contains("LED")), "labels never carry the design name");
        // Materialize the zipped fabrication outputs as files and move each top copper flash 0.1 mm.
        let changed = d.join("changed");
        let mut moved = 0;
        for mut file in files(&b).unwrap() {
            if ext(&file) == "gbr" {
                let text = std::str::from_utf8(&file.bytes).unwrap();
                if text.contains("%TF.FileFunction,Copper,L1,Top*%") {
                    let shifted: Vec<String> = text.lines().map(|line| {
                        if let Some((x, tail)) = line.strip_prefix('X').and_then(|coords| coords.split_once('Y'))
                            && tail.ends_with("D03*")
                        {
                            moved += 1;
                            return format!("X{}Y{tail}", x.parse::<i64>().unwrap() + 100_000);
                        }
                        line.to_owned()
                    }).collect();
                    file.bytes = shifted.join("\n").into_bytes();
                }
            }
            let path = changed.join(&file.rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, &file.bytes).unwrap();
        }
        assert!(moved >= 1, "the fabricated top copper has flashes to move");
        let rep = compare(&a, &changed, Tolerance::default()).unwrap();
        assert!(!rep.passed());
        assert!(rep.checks.iter().any(|c| c.kind == "gerber" && !c.ok), "{}", rep.text());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn xor_area_of_shapes() {
        let sq = |x: i64, w: i64| Layer { name: "a.gbr".into(), function: String::new(), kind: Kind::Copper, side: coppercraft_gerber::read::Side::Top, copper: Some(1), negative: false, skipped: 0,
            objs: vec![coppercraft_gerber::read::Obj { geom: Geom::Poly(vec![coppercraft_geom::pt(x, 0), coppercraft_geom::pt(x + w, 0), coppercraft_geom::pt(x + w, w), coppercraft_geom::pt(x, w)]), clear: false }] };
        let mm = 1_000_000;
        let xor_mm2 = |a: &Layer, b: &Layer| xor_where(&flat(&image(a)), &flat(&image(b))).0;
        assert!(xor_mm2(&sq(0, mm), &sq(0, mm)) < 1e-9);
        // Shifted by half its width: the two halves that do not overlap, 1 mm2 in all (two 0.5 mm2 halves).
        assert!((xor_mm2(&sq(0, mm), &sq(mm / 2, mm)) - 1.0).abs() < 1e-6);
        // A clear object erases: the same square with a clear disc differs by the disc's area.
        let mut c = sq(0, 4 * mm);
        c.objs.push(coppercraft_gerber::read::Obj { geom: Geom::Disc { at: coppercraft_geom::pt(2 * mm, 2 * mm), d: mm }, clear: true });
        let a = xor_mm2(&sq(0, 4 * mm), &c);
        assert!((a - std::f64::consts::PI / 4.0).abs() < 0.01, "{a}");
    }

    #[test]
    fn csv_netlist_and_drill_differences_are_counted() {
        let mut rep = Report::default();
        csv(&mut rep, "csv 1", b"A,B\n1,\"x,y\"\n2,z\n", b"A,B\n1,\"x,y\"\n2,w\n");
        assert!(!rep.checks[0].ok && rep.checks[0].detail.contains("column 2: 1"), "{:?}", rep.checks[0]);
        csv(&mut rep, "csv 2", b"A,B\n1,x\n2,z\n", b"A,B\n2,z\n1,x\n");
        assert!(!rep.checks[1].ok && rep.checks[1].detail.contains("different order"));
        csv(&mut rep, "csv 3", b"A\n1\n", b"A\n1\n");
        assert!(rep.checks[2].ok);
        let net = "[\nR1\n]\n(\nGND\nR1-2\nC1-2\n)\n(\nVCC\nR1-1\n)\n";
        netlist(&mut rep, "n1", net.as_bytes(), net.replace("C1-2\n", "C1-1\n").as_bytes());
        assert!(!rep.checks[3].ok && rep.checks[3].detail.contains("unmatched nets 2"), "{:?}", rep.checks[3]);
        netlist(&mut rep, "n2", net.as_bytes(), net.as_bytes());
        assert!(rep.checks[4].ok);
        netlist(&mut rep, "n3", net.as_bytes(), net.trim_end().trim_end_matches(')').as_bytes());
        assert!(!rep.checks[5].ok);
        let (_, a) = read_text_with_x2("a.gbr", "%ADD10C,0.250*%\n%ADD11R,1.0X0.5*%");
        let (_, b) = read_text_with_x2("b.gbr", "%ADD99R,1X0.50*%%ADD12C,0.25*%");
        assert_eq!(aperture_attributes(&a), aperture_attributes(&b));
        let (_, x2) = read_text_with_x2("a.gbr", "%TF.FileFunction,Copper,L1,Top*%\n%TF.CreationDate,2020*%");
        assert_eq!(file_attributes(&x2).len(), 1);
        let drill = |tool: &str, holes: &str| File {
            rel: "a.drl".into(),
            bytes: format!("M48\nMETRIC\nT1C{tool}\n%\nT1\n{holes}\nM30\n").into_bytes(),
        };
        let mut rep = Report::default();
        fabs(&mut rep, &[drill("0.5", "X1.0Y1.0")], &[drill("0.5", "X1.0Y1.0")], Tolerance::default());
        assert!(rep.passed(), "{:?}", rep.checks);
        for (ours, theirs) in [
            (drill("0.5", "X1.0Y1.0"), drill("0.5", "X2.0Y1.0")),
            (drill("0.5", "X1.0Y1.0"), drill("0.6", "X1.0Y1.0")),
            (drill("0.5", "X1.0Y1.0"), drill("0.5", "X1.0Y1.0\nX2.0Y2.0")),
        ] {
            let mut rep = Report::default();
            fabs(&mut rep, std::slice::from_ref(&ours), std::slice::from_ref(&theirs), Tolerance::default());
            assert!(!rep.passed() && rep.checks.iter().any(|c| c.kind == "drill" && !c.ok), "{:?}", rep.checks);
        }
    }

    #[test]
    fn npth_drill_without_x2_matches_our_npth_file() {
        let ours = File { rel: "board-NPTH.drl".into(), bytes: "M48\n; #@! TF.FileFunction,NonPlated,1,2,NPTH\nMETRIC\nT1C1.0\n%\nT1\nX0Y0\nM30\n".as_bytes().to_vec() };
        let theirs = File { rel: "board-NPTH.drl".into(), bytes: "M48\nMETRIC\nT1C1.0\n%\nT1\nX0Y0\nM30\n".as_bytes().to_vec() };
        let mut report = Report::default();
        fabs(&mut report, std::slice::from_ref(&ours), &[theirs], Tolerance::default());
        assert!(report.passed(), "{:?}", report.checks);
    }

    #[test]
    fn gerber_checks_which_objects_and_apertures_have_each_attribute() {
        let prefix = "%FSLAX46Y46*%%MOMM*%%TA.AperFunction,ViaPad*%%ADD10C,0.25*%%TD*%%TA.AperFunction,SMDPad*%%ADD11C,0.25*%%TD*%";
        let contents = format!("{prefix}D10*%TO.N,NET_A*%X0Y0D03*D11*%TO.N,NET_B*%X1000000Y0D03*%TD*%M02*");
        let ours = File { rel: "copper.gtl".into(), bytes: contents.as_bytes().to_vec() };
        let swapped = |first: &str, second: &str| {
            let bytes = contents.replace(first, "PLACEHOLDER").replace(second, first).replace("PLACEHOLDER", second).into_bytes();
            File { rel: ours.rel.clone(), bytes }
        };
        for altered in [swapped("NET_A", "NET_B"), swapped("ViaPad", "SMDPad"), swapped("D10*", "D11*")] {
            let mut report = Report::default();
            fabs(&mut report, std::slice::from_ref(&ours), &[altered], Tolerance::default());
            assert!(!report.passed(), "{:?}", report.checks);
        }
        let mut report = Report::default();
        fabs(&mut report, std::slice::from_ref(&ours), std::slice::from_ref(&ours), Tolerance::default());
        assert!(report.passed(), "{:?}", report.checks);
    }

    #[test]
    fn gerber_regions_use_active_attributes_without_an_aperture() {
        let file = |function| File {
            rel: "copper.gtl".into(),
            bytes: format!("%FSLAX46Y46*%%MOMM*%%TA.AperFunction,{function}*%G36*X0Y0D02*X2000000Y0D01*X2000000Y2000000D01*X0Y0D01*G37*M02*").into_bytes(),
        };
        let mut report = Report::default();
        fabs(&mut report, &[file("Conductor")], &[file("EtchedComponent")], Tolerance::default());
        assert!(!report.passed(), "{:?}", report.checks);
    }

    #[test]
    fn a_negative_altium_plane_is_read_as_the_board_less_what_it_draws() {
        let file = |rel: &str, body: &str| File { rel: rel.into(), bytes: format!("%FSLAX46Y46*%%MOMM*%{body}M02*").into_bytes() };
        // A 10 mm square outline drawn with a 0.1 mm line: the board inside it runs 0.05 to 9.95 mm.
        let outline = || file("board.gm1", "%ADD10C,0.1*%D10*X0Y0D02*X10000000Y0D01*X10000000Y10000000D01*X0Y10000000D01*X0Y0D01*");
        let ours = [outline(), file("plane.gbr", "%TF.FileFunction,Copper,L2,Inr*%%ADD11C,2*%G36*X50000Y50000D02*X9950000Y50000D01*X9950000Y9950000D01*X50000Y9950000D01*X50000Y50000D01*G37*%LPC*%D11*X5000000Y5000000D03*")];
        let plane = |hole: &str| file("board.GP1", &format!("G04 Layer_Physical_Order=2*\nG04 #@! TF.FilePolarity,Negative*\n%ADD11C,2*%D11*{hole}"));
        let xor = |reference: &[File]| {
            let mut report = Report::default();
            fabs(&mut report, &ours, reference, Tolerance::default());
            let c = report.checks.iter().find(|c| c.item.starts_with("Copper Inner Some(2)")).expect("the plane pairs with layer 2");
            c.detail.split_whitespace().nth(1).unwrap().parse::<f64>().unwrap()
        };
        assert!(xor(&[outline(), plane("X5000000Y5000000D03*")]) < 1e-4);
        // Without the clearance the reference has a 2 mm disc of copper more.
        assert!((xor(&[outline(), plane("")]) - std::f64::consts::PI).abs() < 0.01);
    }

    #[test]
    fn positive_draws_a_negative_plane_as_the_board_less_its_clearances() {
        let read = |rel: &str, body: &str| coppercraft_gerber::read::read_text(rel, &format!("%FSLAX46Y46*%%MOMM*%{body}M02*"));
        let mut layers = vec![
            read("board.gm1", "%ADD10C,0.1*%D10*X0Y0D02*X10000000Y0D01*X10000000Y10000000D01*X0Y10000000D01*X0Y0D01*"),
            read("board.GP1", "G04 Layer_Physical_Order=2*\nG04 #@! TF.FilePolarity,Negative*\n%ADD11C,2*%D11*X5000000Y5000000D03*"),
        ];
        assert!(layers[1].negative && layers[1].kind == Kind::Copper);
        positive(&mut layers);
        let p = &layers[1];
        assert!(!p.negative && matches!(&p.objs[0].geom, Geom::Poly(r) if r.len() >= 4) && !p.objs[0].clear);
        assert!(p.objs[1].clear, "the antipad erases the board");
        assert!(p.dark_at(coppercraft_geom::pt(1_000_000, 1_000_000)) && !p.dark_at(coppercraft_geom::pt(5_000_000, 5_000_000)));
    }

    #[test]
    fn positive_draws_a_negative_plane_on_every_board_of_a_panel_less_its_cutouts() {
        let read = |rel: &str, body: &str| coppercraft_gerber::read::read_text(rel, &format!("%FSLAX46Y46*%%MOMM*%{body}M02*"));
        let square = |x0: i64, s: i64| format!("X{x0}Y{x0}D02*X{}Y{x0}D01*X{}Y{}D01*X{x0}Y{}D01*X{x0}Y{x0}D01*", x0 + s, x0 + s, x0 + s, x0 + s);
        // A 10 mm board at the origin with a 2 mm cutout at 4..6 mm, and a 2 mm board at 20..22 mm.
        let outline = format!("%ADD10C,0.1*%D10*{}{}{}", square(0, 10_000_000), square(4_000_000, 2_000_000), square(20_000_000, 2_000_000));
        let mut layers = vec![read("board.gm1", &outline), read("board.GP1", "G04 Layer_Physical_Order=2*\nG04 #@! TF.FilePolarity,Negative*\n")];
        positive(&mut layers);
        let dark = |x: i64, y: i64| layers[1].dark_at(coppercraft_geom::pt(x, y));
        assert!(dark(1_000_000, 1_000_000) && dark(21_000_000, 21_000_000), "both boards are copper");
        assert!(!dark(5_000_000, 5_000_000), "the cutout is not");
    }

    #[test]
    fn a_negative_plane_without_a_board_outline_fails_rather_than_comparing_nothing() {
        let file = |rel: &str, body: &str| File { rel: rel.into(), bytes: format!("%FSLAX46Y46*%%MOMM*%{body}M02*").into_bytes() };
        // An outline drawn as an open line has no inside either.
        for outline in [false, true] {
            let set = |rel: &str, body: &str| {
                let mut v = vec![file(rel, body)];
                if outline { v.push(file("board.gm1", "%ADD10C,0.1*%D10*X0Y0D02*X10000000Y0D01*")); }
                v
            };
            let ours = set("plane.gbr", "%TF.FileFunction,Copper,L2,Inr*%%ADD11C,2*%D11*X5000000Y5000000D03*");
            let theirs = set("board.GP1", "G04 Layer_Physical_Order=2*\nG04 #@! TF.FilePolarity,Negative*\n%ADD11C,2*%D11*X5000000Y5000000D03*");
            let mut report = Report::default();
            fabs(&mut report, &ours, &theirs, Tolerance::default());
            let c = report.checks.iter().find(|c| c.item.starts_with("Copper Inner Some(2)")).expect("the plane pairs with layer 2");
            assert!(!c.ok && c.detail.contains("board outline"), "{c:?}");
        }
    }

    #[test]
    fn a_negative_plane_on_a_panel_is_read_against_every_board() {
        let file = |rel: &str, body: &str| File { rel: rel.into(), bytes: format!("%FSLAX46Y46*%%MOMM*%{body}M02*").into_bytes() };
        // Two boards side by side: a large one (0..10 mm) and a small one (20..24 mm) with a 1 mm square cutout.
        let square = |x0: i64, y0: i64, s: i64| { let (x1, y1) = (x0 + s, y0 + s); format!("X{x0}Y{y0}D02*X{x1}Y{y0}D01*X{x1}Y{y1}D01*X{x0}Y{y1}D01*X{x0}Y{y0}D01*") };
        let outline = || file("board.gm1", &format!("%ADD10C,0.1*%D10*{}{}{}", square(0, 0, 10_000_000), square(20_000_000, 0, 4_000_000), square(21_000_000, 1_000_000, 1_000_000)));
        let region = |x0: i64, y0: i64, s: i64| { let (x1, y1) = (x0 + s, y0 + s); format!("G36*X{x0}Y{y0}D02*X{x1}Y{y0}D01*X{x1}Y{y1}D01*X{x0}Y{y1}D01*X{x0}Y{y0}D01*G37*") };
        // Our copper fills both boards to the outline's inner edge, leaving the cutout open.
        let big = region(50_000, 50_000, 9_900_000);
        let small = format!("{}%LPC*%{}%LPD*%", region(20_050_000, 50_000, 3_900_000), region(20_950_000, 950_000, 1_100_000));
        let ours = || [outline(), file("plane.gbr", &format!("%TF.FileFunction,Copper,L2,Inr*%{big}{small}"))];
        let plane = || file("board.GP1", "G04 Layer_Physical_Order=2*\nG04 #@! TF.FilePolarity,Negative*\n");
        let xor = |ours: &[File]| {
            let mut report = Report::default();
            fabs(&mut report, ours, &[outline(), plane()], Tolerance::default());
            let c = report.checks.iter().find(|c| c.item.starts_with("Copper Inner Some(2)")).expect("the plane pairs with layer 2");
            c.detail.split_whitespace().nth(1).unwrap().parse::<f64>().unwrap()
        };
        // Only the round outer corners of the cutout's 0.1 mm stroke differ (4 x 0.05^2 x (1 - pi/4)).
        assert!(xor(&ours()) < 0.01, "{}", xor(&ours()));
        // Copper missing from the small board shows, though the large board is the bigger loop.
        let without_small = [outline(), file("plane.gbr", &format!("%TF.FileFunction,Copper,L2,Inr*%{big}"))];
        assert!(xor(&without_small) > 10.0);
    }

    #[test]
    fn csv_checks_fields_beyond_the_header() {
        let mut report = Report::default();
        csv(&mut report, "csv 1", b"Part\nR1,1\n", b"Part\nR1,2\n");
        assert!(!report.passed());
        assert!(report.checks[0].detail.contains("column 2: 1"));
    }

    #[test]
    fn csv_preserves_explicitly_empty_and_rejects_incomplete_quoted_records() {
        let mut report = Report::default();
        csv(&mut report, "csv 1", b"A\n\"\"\n", b"A\n");
        assert!(!report.passed());
        let mut report = Report::default();
        csv(&mut report, "csv 1", b"A\n\"unterminated", b"A\nunterminated");
        assert!(!report.passed());
        assert!(report.checks[0].detail.contains("unterminated"));
    }

    #[test]
    fn raster_page_reader_rejects_empty_malformed_and_missing_pages() {
        let dir = std::env::temp_dir().join(format!("coppercraft-raster-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(raster_pages(&dir, 2).err().unwrap().contains("no raster pages"));
        std::fs::write(dir.join("p-1.pgm"), b"P5\n# comment\n1 1\n255\n\x20").unwrap();
        std::fs::write(dir.join("p-2.pgm"), b"P5\n1 1\n255\n").unwrap();
        assert!(raster_pages(&dir, 2).err().unwrap().contains("malformed PDF raster page 2"));
        std::fs::rename(dir.join("p-2.pgm"), dir.join("p-3.pgm")).unwrap();
        assert!(raster_pages(&dir, 2).err().unwrap().contains("page 2 is missing"));
        std::fs::remove_file(dir.join("p-3.pgm")).unwrap();
        assert!(raster_pages(&dir, 2).err().unwrap().contains("expected 2"));
        let pages = raster_pages(&dir, 1).unwrap();
        assert_eq!(pages[0].2, [0x20]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(pgm(b"P5\n999999999999999999 999999999999999999\n255\n").is_none());
    }

    #[test]
    fn pdf_pixels_compare_when_poppler_is_installed() {
        if !poppler() {
            coppercraft_skips::skip("pdf_pixels_compare_when_poppler_is_installed", "poppler");
            return;
        }
        let page = |x: f64| {
            let mut d = coppercraft_render::pdf::Doc::new("t");
            let mut p = coppercraft_render::pdf::Page::new((200.0, 200.0));
            p.line((10.0, 10.0), (10.0 + x as f32, 100.0), 4.0, 0x000000);
            d.pages.push(p);
            d.to_bytes()
        };
        let mut rep = Report::default();
        pdf(&mut rep, "pdf 1", &page(50.0), &page(50.0), Tolerance::default());
        assert!(rep.checks.iter().all(|c| c.ok), "{}", rep.text());
        pdf(&mut rep, "pdf 2", &page(50.0), &page(90.0), Tolerance::default());
        assert!(rep.checks.iter().any(|c| !c.ok && c.item.contains("page 1")), "{}", rep.text());
    }
}
