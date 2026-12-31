//! The on-disk mesh cache: one small binary file per STEP file, named by the SHA-256 of the
//! file's bytes and the mesher that made it, so a changed file or a new mesher never reads a
//! stale mesh. A file that does not mesh is remembered too, as an empty entry.
//!
//! The folder is `COPPERCRAFT_MESH_CACHE` when set (`off` turns the cache off), otherwise the
//! user's cache folder: `~/Library/Caches/coppercraft/meshes` on macOS,
//! `$XDG_CACHE_HOME/coppercraft/meshes` (or `~/.cache/...`) elsewhere, `%LOCALAPPDATA%` on Windows.
//! Entries are written to a temporary name and renamed, so two processes never see half a file.

use cad_mesh::Mesh;
use cad_values::Vec3;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The mesher and its settings: part of every key. Change it with the SolidCraft rev or the
/// mesh quality, or when `mesh_of_step` changes what it keeps.
const MESHER: &str = "solidcraft feb7a6c standard v2";
/// The same for the meshes that are only drawn: change it with the quick reader too.
const DRAWN: &str = "quick 1, solidcraft feb7a6c standard v2";
const MAGIC: &[u8; 8] = b"CCMESH\x01\x00";

/// The cache folder, or none when the cache is off or there is no home folder.
pub fn dir() -> Option<PathBuf> {
    match std::env::var_os("COPPERCRAFT_MESH_CACHE") {
        Some(v) if v == "off" || v.is_empty() => return None,
        Some(v) => return Some(PathBuf::from(v)),
        None => {}
    }
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Caches"))
    } else if cfg!(windows) {
        env("LOCALAPPDATA")
    } else {
        env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|h| h.join(".cache")))
    }?;
    Some(base.join("coppercraft").join("meshes"))
}

/// The STEP file's mesh: from the cache when it is there, otherwise made by `make` and stored.
/// Viewport-quality meshes (`display`) are kept apart from the ones checks and exports read.
pub fn mesh(step: &[u8], display: bool, make: impl FnOnce(&[u8]) -> Option<Mesh>) -> Option<Mesh> {
    match dir() {
        Some(d) if display => mesh_in(&d.join("display"), DRAWN, step, make),
        Some(d) => mesh_in(&d, MESHER, step, make),
        None => make(step),
    }
}

pub(crate) fn mesh_in(dir: &Path, mesher: &str, step: &[u8], make: impl FnOnce(&[u8]) -> Option<Mesh>) -> Option<Mesh> {
    let path = dir.join(key(mesher, step));
    if let Some(hit) = std::fs::read(&path).ok().and_then(|b| decode(&b)) {
        return hit;
    }
    let m = make(step);
    // A cache that cannot be written is only slower, never an error.
    if std::fs::create_dir_all(dir).is_ok() {
        let tmp = dir.join(format!(".{}.{}", key(mesher, step), std::process::id()));
        if std::fs::write(&tmp, encode(m.as_ref())).is_ok() && std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    m
}

fn key(mesher: &str, step: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(mesher.as_bytes());
    h.update([0]);
    h.update(step);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() + ".mesh"
}

/// Magic, vertex and triangle counts, then positions and normals (f64 x, y, z), triangles
/// (three u32) and each triangle's colour (u32, see `coppercraft_3d::paint`), all little-endian. No counts: no mesh.
fn encode(m: Option<&Mesh>) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let Some(m) = m else { return out };
    out.extend((m.positions.len() as u64).to_le_bytes());
    out.extend((m.triangles.len() as u64).to_le_bytes());
    for v in m.positions.iter().chain(&m.normals) {
        for c in [v.x, v.y, v.z] {
            out.extend(c.to_le_bytes());
        }
    }
    for t in &m.triangles {
        for k in t {
            out.extend(k.to_le_bytes());
        }
    }
    for f in &m.tri_face {
        out.extend(f.to_le_bytes());
    }
    out
}

/// `Some(None)` for a remembered failure, `None` when the entry is not a valid cache file.
fn decode(b: &[u8]) -> Option<Option<Mesh>> {
    let rest = b.strip_prefix(MAGIC)?;
    if rest.is_empty() {
        return Some(None);
    }
    let mut at = 0;
    let mut take = |n: usize| -> Option<&[u8]> {
        let s = rest.get(at..at + n)?;
        at += n;
        Some(s)
    };
    let u64_ = |s: &[u8]| u64::from_le_bytes(s.try_into().unwrap());
    let (nv, nt) = (u64_(take(8)?), u64_(take(8)?));
    let expected = nv.checked_mul(48)?.checked_add(nt.checked_mul(16)?)?.checked_add(16)?;
    if u64::try_from(rest.len()).ok()? != expected {
        return None;
    }
    let (nv, nt) = (usize::try_from(nv).ok()?, usize::try_from(nt).ok()?);
    let f64_ = |s: &[u8]| f64::from_le_bytes(s.try_into().unwrap());
    let u32_ = |s: &[u8]| u32::from_le_bytes(s.try_into().unwrap());
    let mut vecs = |n: usize| -> Option<Vec<Vec3>> { (0..n).map(|_| take(24).map(|s| Vec3::new(f64_(&s[..8]), f64_(&s[8..16]), f64_(&s[16..])))).collect() };
    let positions = vecs(nv)?;
    let normals = vecs(nv)?;
    let triangles = (0..nt).map(|_| take(12).map(|s| [u32_(&s[..4]), u32_(&s[4..8]), u32_(&s[8..])])).collect::<Option<Vec<_>>>()?;
    let tri_face = (0..nt).map(|_| take(4).map(u32_)).collect::<Option<Vec<_>>>()?;
    if triangles.iter().flatten().any(|&k| k as usize >= nv) {
        return None;
    }
    Some(Some(Mesh { positions, normals, triangles, tri_face, ..Mesh::default() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn tri() -> Mesh {
        let v = |x, y, z| Vec3::new(x, y, z);
        Mesh { positions: vec![v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 1.5, 0.25)], normals: vec![v(0.0, 0.0, 1.0); 3], triangles: vec![[0, 1, 2]], tri_face: vec![7], ..Mesh::default() }
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("coppercraft-mesh-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// The second read of the same bytes comes from disk without meshing; other bytes mesh.
    #[test]
    fn a_mesh_is_made_once_and_read_back_exactly() {
        let d = scratch("hit");
        let made = Cell::new(0);
        let make = |_: &[u8]| {
            made.set(made.get() + 1);
            Some(tri())
        };
        let a = mesh_in(&d, MESHER, b"step a", make).unwrap();
        let b = mesh_in(&d, MESHER, b"step a", make).unwrap();
        assert_eq!(made.get(), 1, "the second read is a cache hit");
        assert_eq!((a.positions, a.normals, a.triangles, a.tri_face), (b.positions, b.normals, b.triangles, b.tri_face));
        mesh_in(&d, MESHER, b"step b", make);
        assert_eq!(made.get(), 2, "different bytes are a different entry");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_corrupt_count_is_a_cache_miss_without_overflow() {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(u64::MAX.to_le_bytes());
        bytes.extend(0u64.to_le_bytes());
        assert!(decode(&bytes).is_none());
    }

    #[test]
    fn failures_are_remembered_and_broken_entries_are_remade() {
        let d = scratch("fail");
        let made = Cell::new(0);
        let none = |_: &[u8]| {
            made.set(made.get() + 1);
            None
        };
        assert!(mesh_in(&d, MESHER, b"bad", none).is_none());
        assert!(mesh_in(&d, MESHER, b"bad", none).is_none());
        assert_eq!(made.get(), 1);
        // A truncated entry is not trusted: it is made again and rewritten.
        let path = d.join(key(MESHER, b"good"));
        let mut bytes = encode(Some(&tri()));
        bytes.truncate(bytes.len() - 3);
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(mesh_in(&d, MESHER, b"good", |_| Some(tri())).unwrap().triangles, [[0, 1, 2]]);
        assert_eq!(decode(&std::fs::read(&path).unwrap()).unwrap().unwrap().tri_face, [7]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
