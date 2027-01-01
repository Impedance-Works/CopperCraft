//! Altium write-back: import, edit, export, re-read. A synthetic PcbDoc covers it everywhere; the
//! local test designs (skipped when absent) prove it on a real board. Prints counts and pass/fail
//! only, never names or contents.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{PcbDoc, PropRecord, Record, Track};
use coppercraft_model::geom::pt;
use coppercraft_model::pcb::{Item, Kind};
use std::path::{Path, PathBuf};

mod moves;
mod parts_moved;
mod objects;
mod part_fields;
mod vias_nets;
use parts_moved::owned;

/// 0.254 mm: exactly 100000 Altium units (10 mil).
const DX: i64 = 254_000;
const DU: i32 = 100_000;

struct Dir(std::rc::Rc<tempfile::TempDir>, PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let temp = std::rc::Rc::new(tempfile::Builder::new().prefix(name).tempdir().unwrap());
        let path = temp.path().to_path_buf();
        Dir(temp, path)
    }
    fn join(&self, p: impl AsRef<Path>) -> Dir {
        Dir(self.0.clone(), self.1.join(p))
    }
}

impl std::ops::Deref for Dir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.1
    }
}

impl AsRef<Path> for Dir {
    fn as_ref(&self) -> &Path {
        &self.1
    }
}

fn scratch(name: &str) -> Dir {
    Dir::new(name)
}

fn track(net: u16, x1: i32, y1: i32) -> Track {
    let mut d = vec![1u8, 0x0C, 0x00];
    d.extend_from_slice(&net.to_le_bytes());
    d.extend_from_slice(&[0xFF; 8]);
    for v in [x1, y1, x1 + 500_000, y1, 100_000] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    d.extend_from_slice(&[0; 12]);
    let mut r = vec![4u8];
    r.extend_from_slice(&(d.len() as u32).to_le_bytes());
    r.extend(d);
    Track::from_raw(r)
}

/// A small PcbDoc: two nets and three tracks.
fn synthetic(path: &Path) {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NAME", "Top Layer")]));
    doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "GND")]));
    doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "VCC")]));
    for (i, n) in [0u16, 1, 0xFFFF].into_iter().enumerate() {
        doc.tracks_mut().push(track(n, 1_000_000 * i as i32, 2_000_000));
    }
    // Unique ids of the three tracks, referred to by index.
    let mut c = doc.to_compound();
    let ids: Vec<u8> = (0..3).flat_map(|i| PropRecord::from_pairs(&[("PRIMITIVEINDEX", i.to_string()), ("PRIMITIVEOBJECTID", "Track".into()), ("UNIQUEID", format!("ID{i}"))]).raw().to_vec()).collect();
    c.storages.push("/UniqueIDPrimitiveInformation".into());
    c.streams.push(coppercraft_altium::ole::Stream { path: "/UniqueIDPrimitiveInformation/Header".into(), data: 3u32.to_le_bytes().to_vec() });
    c.streams.push(coppercraft_altium::ole::Stream { path: "/UniqueIDPrimitiveInformation/Data".into(), data: ids });
    c.write(path).unwrap();
}

/// (`PRIMITIVEOBJECTID`, `PRIMITIVEINDEX`, `UNIQUEID`) of every per-primitive information record.
fn infos(doc: &PcbDoc) -> Vec<(String, i64, String)> {
    let mut out = vec![];
    for name in coppercraft_altium_import::writeback::INDEXED {
        if let Some(coppercraft_altium::pcb::Data::Props(r)) = doc.streams.get(name) {
            out.extend(r.items.iter().map(|p| (p.get("PRIMITIVEOBJECTID").unwrap_or_default(), p.get_i64("PRIMITIVEINDEX").unwrap_or(-1), p.get("UNIQUEID").unwrap_or_default())));
        }
    }
    out
}

/// The file `name` of the project, in whatever folder below it.
fn original(prj: &Path, name: &str) -> PathBuf {
    let mut dirs = vec![prj.parent().unwrap().to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
            if e.is_dir() {
                dirs.push(e);
            } else if e.file_name().is_some_and(|f| f == name) {
                return e;
            }
        }
    }
    panic!("the project has no such file")
}

fn free_track(items: &mut [coppercraft_model::Shared<Item>]) -> (&mut Item, u32) {
    let it = &mut **items.iter_mut().find(|i| matches!(i.kind, Kind::Track { .. }) && i.origin.as_ref().is_some_and(|o| o.stream == "Tracks6")).expect("a free track");
    let k = it.origin.as_ref().unwrap().index;
    (it, k)
}

fn shift(it: &mut Item) {
    if let Kind::Track { a, b, .. } = &mut it.kind {
        *a = *a + pt(DX, 0);
        *b = *b + pt(DX, -DX);
    }
}

/// Bytes that differ between two equally long files (None if the lengths differ).
fn byte_diff(a: &[u8], b: &[u8]) -> Option<usize> {
    (a.len() == b.len()).then(|| a.iter().zip(b).filter(|(x, y)| x != y).count())
}

/// Checks that `edited` differs from `orig` only in track `k`, moved by (DU, 0)-(DU, -DU).
fn only_track_moved(orig: &[u8], edited: &[u8], k: usize) {
    let (a, b) = (PcbDoc::from_bytes(orig).unwrap(), PcbDoc::from_bytes(edited).unwrap());
    assert_eq!(a.compound.streams.len(), b.compound.streams.len());
    for (x, y) in a.compound.streams.iter().zip(&b.compound.streams) {
        assert_eq!(x.path, y.path);
        if x.path != "/Tracks6/Data" {
            assert!(x.data == y.data, "a stream other than Tracks6 changed");
        }
    }
    assert_eq!(a.tracks().len(), b.tracks().len());
    let differ: Vec<usize> = (0..a.tracks().len()).filter(|&i| a.tracks()[i] != b.tracks()[i]).collect();
    assert_eq!(differ, vec![k], "exactly the edited track record differs");
    let (t, u) = (&a.tracks()[k], &b.tracks()[k]);
    assert_eq!((u.x1(), u.y1(), u.x2(), u.y2()), (t.x1() + DU, t.y1(), t.x2() + DU, t.y2() - DU));
    assert_eq!(u.width(), t.width());
    // x1, x2 and y2 changed: at most 12 bytes of the file, nothing else.
    let n = byte_diff(orig, edited).expect("same file length");
    assert!(n > 0 && n <= 12, "{n} bytes differ");
}

mod sheets;
