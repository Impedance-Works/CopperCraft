//! Shared helpers: unit conversion, ids, names and the nodes KiCad repeats everywhere.

use crate::sexpr::{Node, node};
use coppercraft_model::geom::{Coord, Point};
use std::collections::HashSet;
use std::path::Path;

pub const GENERATOR: &str = "coppercraft";
pub const GENERATOR_VERSION: &str = "0.1";

/// Nanometres to millimetres.
pub fn mm(c: Coord) -> f64 {
    c as f64 / 1_000_000.0
}

/// The most bytes a KiCad file read for import may be. Large boards with filled zones reach a few
/// hundred MB, so this leaves room for them.
pub const MAX_FILE_BYTES: u64 = 1 << 30;

/// A byte count for people, with the exact number of bytes.
fn shown_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let (n, unit) = if bytes < 1_048_576 {
        (bytes as f64 / 1024.0, "KB")
    } else if bytes < 1_073_741_824 {
        (bytes as f64 / 1_048_576.0, "MB")
    } else {
        (bytes as f64 / 1_073_741_824.0, "GB")
    };
    format!("{n:.1} {unit} ({bytes} bytes)")
}

fn too_large(path: &Path, bytes: u64, limit: u64) -> String {
    format!(
        "{}: it is too large to import: {}, over the limit of {} for a KiCad file; check it is the right file, remove what you do not need in KiCad, or split it into smaller files, then import again",
        path.display(),
        shown_size(bytes),
        shown_size(limit)
    )
}

/// The refusal for a file over [`MAX_FILE_BYTES`], when it is one.
pub(crate) fn size_refusal(path: &Path) -> Option<String> {
    let file = std::fs::metadata(path).ok()?;
    (file.len() > MAX_FILE_BYTES).then(|| too_large(path, file.len(), MAX_FILE_BYTES))
}

/// Read a file as text, telling a folder, a file over `limit` bytes or bytes that are not UTF-8
/// apart from a damaged file.
pub fn read_text_within(path: &Path, limit: u64) -> Result<String, String> {
    if path.is_dir() {
        return Err(format!("{}: it is a folder, not a file; move or rename it, then import again", path.display()));
    }
    if let Ok(file) = std::fs::metadata(path)
        && file.len() > limit
    {
        return Err(too_large(path, file.len(), limit));
    }
    std::fs::read_to_string(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::InvalidData {
            format!("{}: it is not UTF-8 text, so it is damaged or of another kind; restore it from a backup, or open and save it in KiCad", path.display())
        } else {
            format!("{}: it could not be read ({e}); restore it from a backup, or check that it is there and readable", path.display())
        }
    })
}

/// Read a KiCad file as text, refusing one over [`MAX_FILE_BYTES`] before reading it.
pub fn read_text(path: &Path) -> Result<String, String> {
    read_text_within(path, MAX_FILE_BYTES)
}

/// A stable UUID derived from a seed, so re-exporting the same project gives the same files.
pub fn uuid(seed: &str) -> String {
    fn fnv(seed: &str, basis: u64) -> u64 {
        let mut h = basis;
        for b in seed.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
        h ^ (h >> 29)
    }
    let a = fnv(seed, 0xcbf2_9ce4_8422_2325);
    let b = fnv(seed, 0x8422_2325_cbf2_9ce4 ^ 0x9e37_79b9_7f4a_7c15);
    let hi = (a & 0xffff_ffff_ffff_0fff) | 0x4000;
    let lo = (b & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        (hi >> 32) as u32,
        ((hi >> 16) & 0xffff) as u16,
        (hi & 0xffff) as u16,
        (lo >> 48) as u16,
        lo & 0xffff_ffff_ffff
    )
}

/// A name safe for file names and library entries: alphanumerics and `-_.+` only.
pub fn sanitize(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_alphanumeric() || "-_.+".contains(c) { c } else { '_' }).collect();
    let t = t.trim_matches('_').to_string();
    if t.is_empty() { "unnamed".into() } else { t }
}

/// Hands out unique names: the second request for `X` gets `X_2`.
#[derive(Debug, Default)]
pub struct Unique(HashSet<String>);

impl Unique {
    /// Reserve a name that is already used, so `take` will not hand it out.
    pub fn reserve(&mut self, name: &str) {
        self.0.insert(name.to_lowercase());
    }

    /// Whether `name` has been taken or reserved.
    pub fn contains(&self, name: &str) -> bool {
        self.0.contains(&name.to_lowercase())
    }

    pub fn take(&mut self, base: &str) -> String {
        let mut name = base.to_string();
        let mut n = 2;
        while !self.0.insert(name.to_lowercase()) {
            name = format!("{base}_{n}");
            n += 1;
        }
        name
    }
}

pub fn at(x: f64, y: f64) -> Node {
    node("at").num(x).num(y)
}

pub fn at_angle(x: f64, y: f64, a: f64) -> Node {
    node("at").num(x).num(y).num(a)
}

pub fn xy(x: f64, y: f64) -> Node {
    node("xy").num(x).num(y)
}

pub fn pts(points: &[(f64, f64)]) -> Node {
    node("pts").children(points.iter().map(|&(x, y)| xy(x, y)))
}

pub fn font(size: f64) -> Node {
    node("font").child(node("size").num(size).num(size))
}

/// `(effects (font (size s s)) [(justify ..)] [(hide yes)])`.
pub fn effects(size: f64, justify: Option<&str>, hide: bool) -> Node {
    let mut e = node("effects").child(font(size));
    if let Some(j) = justify.filter(|j| !j.is_empty()) {
        let mut jn = node("justify");
        for w in j.split(' ') {
            jn = jn.atom(w);
        }
        e = e.child(jn);
    }
    if hide {
        e = e.child(node("hide").atom("yes"));
    }
    e
}

pub fn norm_angle(a: f64) -> f64 {
    let a = a.rem_euclid(360.0);
    if (a - 360.0).abs() < 1e-9 { 0.0 } else { a }
}

/// Snap an angle to the nearest quarter turn (schematic labels only take those).
pub fn quarter(a: f64) -> f64 {
    norm_angle((a / 90.0).round() * 90.0)
}

pub fn bbox_points(pts: impl IntoIterator<Item = Point>) -> Option<(Point, Point)> {
    let mut it = pts.into_iter();
    let first = it.next()?;
    let (mut lo, mut hi) = (first, first);
    for p in it {
        lo.x = lo.x.min(p.x);
        lo.y = lo.y.min(p.y);
        hi.x = hi.x.max(p.x);
        hi.y = hi.y.max(p.y);
    }
    Some((lo, hi))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuids_are_stable_and_well_formed() {
        let a = uuid("x");
        assert_eq!(a, uuid("x"));
        assert_ne!(a, uuid("y"));
        assert_eq!(a.len(), 36);
        assert_eq!(a.as_bytes()[14], b'4');
    }

    #[test]
    fn unique_names() {
        let mut u = Unique::default();
        assert_eq!(u.take("R"), "R");
        assert_eq!(u.take("r"), "r_2");
        assert_eq!(u.take("R"), "R_3");
        u.reserve("R_4");
        assert!(u.contains("r_4"));
        assert_eq!(u.take("R"), "R_5");
    }

    #[test]
    fn sanitize_names() {
        assert_eq!(sanitize("a b:c/d"), "a_b_c_d");
        assert_eq!(sanitize(""), "unnamed");
    }

    #[test]
    fn a_file_over_the_limit_is_refused_before_reading() {
        let path = std::env::temp_dir().join(format!("coppercraft-kicad-limit-{}", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(11).unwrap();
        drop(file);
        let error = read_text_within(&path, 10).unwrap_err();
        assert!(error.contains(&path.display().to_string()) && error.contains("11 bytes") && error.contains("10 bytes") && error.contains("limit") && error.contains("import again"), "{error}");
        std::fs::write(&path, "ok").unwrap();
        assert_eq!(read_text_within(&path, 2).unwrap(), "ok");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn size_limits_are_checked_at_the_boundary_and_sizes_read_plainly() {
        let dir = std::env::temp_dir().join(format!("coppercraft-kicad-limit-edge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("f.kicad_sym");
        std::fs::write(&file, "ok").unwrap();
        assert_eq!(read_text_within(&file, 2).unwrap(), "ok");
        let e = read_text_within(&file, 1).unwrap_err();
        assert!(e.contains("f.kicad_sym") && e.contains("2 bytes") && e.contains("1 bytes") && e.contains("limit"), "{e}");
        let folder = dir.join("folder");
        std::fs::create_dir(&folder).unwrap();
        let e = read_text_within(&folder, 10).unwrap_err();
        assert!(e.contains("folder") && e.contains("not a file"), "{e}");
        let e = read_text_within(&dir.join("missing"), 10).unwrap_err();
        assert!(e.contains("missing") && e.contains("could not be read"), "{e}");
        let bad = dir.join("bad.kicad_mod");
        std::fs::write(&bad, [0xffu8]).unwrap();
        let e = read_text_within(&bad, 10).unwrap_err();
        assert!(e.contains("bad.kicad_mod") && e.contains("UTF-8"), "{e}");
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(shown_size(0), "0 bytes");
        assert_eq!(shown_size(1023), "1023 bytes");
        assert_eq!(shown_size(1024), "1.0 KB (1024 bytes)");
        assert_eq!(shown_size(1_048_576), "1.0 MB (1048576 bytes)");
        assert_eq!(shown_size(MAX_FILE_BYTES), "1.0 GB (1073741824 bytes)");
    }
}
