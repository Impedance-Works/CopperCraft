//! Write-back into an existing compound file without rebuilding it. [`crate::ole::Compound`]
//! writes a fresh container, which keeps every stream but not Altium's sector layout; this
//! module starts from the original file's bytes instead and overwrites only the streams that
//! changed, so a file with one edited record differs from the original in that record alone.
//!
//! A stream that keeps its length is overwritten in place, sector by sector (the directory, FAT
//! and every other byte stay as they were). A stream whose length changes, or a new stream, is
//! written through `cfb`, which reallocates its chain and updates the directory entry.

use crate::ole::Compound;
use crate::pcb::PcbDoc;
use crate::sch::SchDoc;
use std::io::{Cursor, Seek, SeekFrom, Write};

const FREE_OR_END: u32 = 0xFFFF_FFFA;

fn u16_at(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn err(msg: impl Into<String>) -> crate::Error {
    crate::Error::Format { stream: "compound file".into(), at: 0, msg: msg.into() }
}

/// Just enough of a compound file to find where a stream's bytes live.
struct Layout<'a> {
    file: &'a [u8],
    shift: u32,
    mini_shift: u32,
    cutoff: u64,
    fat: Vec<u32>,
    minifat: Vec<u32>,
    /// File offsets of the mini stream's sectors (the root entry's chain).
    mini_container: Vec<usize>,
    /// (path, start sector, size) of every stream.
    streams: Vec<(String, u32, u64)>,
}

impl<'a> Layout<'a> {
    fn read(file: &'a [u8]) -> crate::Result<Layout<'a>> {
        if file.len() < 512 || file[..8] != [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1] {
            return Err(err("not an OLE compound file"));
        }
        let shift = u32::from(u16_at(file, 0x1E));
        let mini_shift = u32::from(u16_at(file, 0x20));
        if !(7..=16).contains(&shift) || mini_shift >= shift {
            return Err(err("unsupported sector size"));
        }
        let ssize = 1usize << shift;
        let sector = |id: u32| -> crate::Result<&[u8]> {
            let at = (id as usize + 1) << shift;
            file.get(at..at + ssize).ok_or_else(|| err(format!("sector {id} is past the end of the file")))
        };
        // DIFAT: 109 entries in the header, then chained DIFAT sectors.
        let mut fat_sectors: Vec<u32> = (0..109).map(|i| u32_at(file, 0x4C + 4 * i)).filter(|&s| s < FREE_OR_END).collect();
        let (mut next, mut guard) = (u32_at(file, 0x44), 0);
        while next < FREE_OR_END && guard < 1 << 16 {
            let s = sector(next)?;
            let per = ssize / 4 - 1;
            fat_sectors.extend((0..per).map(|i| u32_at(s, 4 * i)).filter(|&v| v < FREE_OR_END));
            next = u32_at(s, 4 * per);
            guard += 1;
        }
        let mut fat = Vec::with_capacity(fat_sectors.len() * ssize / 4);
        for &f in &fat_sectors {
            let s = sector(f)?;
            fat.extend((0..ssize / 4).map(|i| u32_at(s, 4 * i)));
        }
        let mut out = Layout { file, shift, mini_shift, cutoff: u64::from(u32_at(file, 0x38)), fat, minifat: vec![], mini_container: vec![], streams: vec![] };
        for s in out.chain(u32_at(file, 0x3C))? {
            let d = sector(s)?;
            out.minifat.extend((0..ssize / 4).map(|i| u32_at(d, 4 * i)));
        }
        let mut dir = vec![];
        for s in out.chain(u32_at(file, 0x30))? {
            dir.extend_from_slice(sector(s)?);
        }
        let entry = |i: u32| dir.get(i as usize * 128..i as usize * 128 + 128);
        let root = entry(0).ok_or_else(|| err("no root directory entry"))?;
        out.mini_container = out.chain(u32_at(root, 0x74))?.into_iter().map(|s| (s as usize + 1) << shift).collect();
        // Walk the tree: each storage's children form a binary tree through left/right links.
        let mut stack = vec![(u32_at(root, 0x4C), String::new())];
        let mut seen = 0usize;
        while let Some((id, parent)) = stack.pop() {
            if id >= FREE_OR_END {
                continue;
            }
            seen += 1;
            let e = entry(id).ok_or_else(|| err(format!("directory entry {id} is missing")))?;
            if seen > dir.len() / 128 + 1 {
                return Err(err("the directory has a loop"));
            }
            let nlen = (usize::from(u16_at(e, 0x40)) / 2).saturating_sub(1).min(31);
            let name = String::from_utf16_lossy(&(0..nlen).map(|k| u16_at(e, 2 * k)).collect::<Vec<_>>());
            let path = format!("{parent}/{name}");
            stack.push((u32_at(e, 0x44), parent.clone()));
            stack.push((u32_at(e, 0x48), parent));
            match e[0x42] {
                1 => stack.push((u32_at(e, 0x4C), path)),
                2 => {
                    let size = u64::from(u32_at(e, 0x78)) | if shift == 12 { u64::from(u32_at(e, 0x7C)) << 32 } else { 0 };
                    out.streams.push((path, u32_at(e, 0x74), size));
                }
                _ => {}
            }
        }
        Ok(out)
    }

    fn walk(table: &[u32], start: u32) -> crate::Result<Vec<u32>> {
        let mut out = vec![];
        let mut s = start;
        while s < FREE_OR_END {
            if out.len() > table.len() {
                return Err(err("a sector chain loops"));
            }
            out.push(s);
            s = *table.get(s as usize).ok_or_else(|| err(format!("sector {s} is outside the allocation table")))?;
        }
        Ok(out)
    }

    fn chain(&self, start: u32) -> crate::Result<Vec<u32>> {
        Self::walk(&self.fat, start)
    }

    /// File byte ranges holding a stream's data, in order, covering exactly `size` bytes.
    fn ranges(&self, start: u32, size: u64) -> crate::Result<Vec<(usize, usize)>> {
        let mut out = vec![];
        let mut left = size as usize;
        if size < self.cutoff {
            let msize = 1usize << self.mini_shift;
            let per = 1usize << (self.shift - self.mini_shift);
            for m in Self::walk(&self.minifat, start)? {
                if left == 0 {
                    break;
                }
                let m = m as usize;
                let base = *self.mini_container.get(m / per).ok_or_else(|| err("mini sector outside the mini stream"))?;
                let n = left.min(msize);
                out.push((base + (m % per) * msize, n));
                left -= n;
            }
        } else {
            let ssize = 1usize << self.shift;
            for s in self.chain(start)? {
                if left == 0 {
                    break;
                }
                let n = left.min(ssize);
                out.push(((s as usize + 1) << self.shift, n));
                left -= n;
            }
        }
        if left > 0 || out.iter().any(|&(at, n)| at + n > self.file.len()) {
            return Err(err("a stream is shorter than its directory entry says"));
        }
        Ok(out)
    }
}

/// Copy of `original` with each `(path, data)` stream replaced. Streams not named keep every byte;
/// a replacement of the same length changes only that stream's data bytes.
pub fn patch_streams(original: &[u8], changes: &[(&str, &[u8])]) -> crate::Result<Vec<u8>> {
    let layout = Layout::read(original)?;
    let mut out = original.to_vec();
    let mut resized = vec![];
    for &(path, data) in changes {
        match layout.streams.iter().find(|s| s.0 == path) {
            Some(&(_, start, size)) if size == data.len() as u64 => {
                let mut p = 0;
                for (at, n) in layout.ranges(start, size)? {
                    out[at..at + n].copy_from_slice(&data[p..p + n]);
                    p += n;
                }
            }
            _ => resized.push((path, data)),
        }
    }
    if resized.is_empty() {
        return Ok(out);
    }
    let mut file = cfb::CompoundFile::open(Cursor::new(out))?;
    for (path, data) in resized {
        if file.is_stream(path) {
            let mut s = file.open_stream(path)?;
            s.set_len(data.len() as u64)?;
            s.seek(SeekFrom::Start(0))?;
            s.write_all(data)?;
            s.flush()?;
        } else {
            if let Some(parent) = std::path::Path::new(path).parent().filter(|p| p != &std::path::Path::new("/"))
                && !file.is_storage(parent)
            {
                file.create_storage_all(parent)?;
            }
            let mut s = file.create_stream(path)?;
            s.write_all(data)?;
            s.flush()?;
        }
    }
    file.flush()?;
    Ok(file.into_inner().into_inner())
}

/// The streams of `new` that differ from (or are missing in) `old`.
fn changed<'a>(old: &Compound, new: &'a Compound) -> Vec<(&'a str, &'a [u8])> {
    new.streams.iter().filter(|s| old.stream(&s.path) != Some(s.data.as_slice())).map(|s| (s.path.as_str(), s.data.as_slice())).collect()
}

/// A PcbDoc written back over the bytes it was read from: only edited records change.
pub fn pcb_doc(doc: &PcbDoc, original: &[u8]) -> crate::Result<Vec<u8>> {
    let new = doc.to_compound();
    patch_streams(original, &changed(&doc.compound, &new))
}

/// A SchDoc written back over the bytes it was read from.
pub fn sch_doc(doc: &SchDoc, original: &[u8]) -> crate::Result<Vec<u8>> {
    let new = doc.to_compound()?;
    patch_streams(original, &changed(&doc.compound, &new))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ole::Stream;

    fn sample() -> Vec<u8> {
        let mut c = Compound::default();
        c.storages.push("/Tracks6".into());
        c.streams.push(Stream { path: "/FileHeader".into(), data: b"PCB 6.0 Binary File".to_vec() });
        c.streams.push(Stream { path: "/Tracks6/Header".into(), data: vec![2, 0, 0, 0] });
        // one stream in the mini stream, one large enough for regular sectors
        c.streams.push(Stream { path: "/Tracks6/Data".into(), data: (0..300u32).map(|i| i as u8).collect() });
        c.streams.push(Stream { path: "/Big/Data".into(), data: (0..9000u32).map(|i| (i * 7) as u8).collect() });
        c.to_bytes().unwrap()
    }

    #[test]
    fn same_length_patch_changes_only_the_stream_bytes() {
        let orig = sample();
        for path in ["/Tracks6/Data", "/Big/Data"] {
            let c = Compound::from_bytes(&orig).unwrap();
            let mut data = c.stream(path).unwrap().to_vec();
            let k = data.len() - 5;
            data[3] ^= 0xFF;
            data[k] ^= 0xFF;
            let out = patch_streams(&orig, &[(path, &data)]).unwrap();
            assert_eq!(out.len(), orig.len());
            assert_eq!(out.iter().zip(&orig).filter(|(a, b)| a != b).count(), 2, "{path}");
            let back = Compound::from_bytes(&out).unwrap();
            assert_eq!(back.stream(path), Some(data.as_slice()));
            assert_eq!(back.stream("/FileHeader"), c.stream("/FileHeader"));
        }
        assert_eq!(patch_streams(&orig, &[]).unwrap(), orig);
    }

    #[test]
    fn resized_and_new_streams_go_through_cfb() {
        let orig = sample();
        let longer: Vec<u8> = (0..5000u32).map(|i| i as u8).collect();
        let out = patch_streams(&orig, &[("/Tracks6/Data", &longer), ("/Arcs6/Data", &[1, 2, 3]), ("/Tracks6/Header", &[3, 0, 0, 0])]).unwrap();
        let back = Compound::from_bytes(&out).unwrap();
        assert_eq!(back.stream("/Tracks6/Data"), Some(longer.as_slice()));
        assert_eq!(back.stream("/Arcs6/Data"), Some(&[1, 2, 3][..]));
        assert_eq!(back.stream("/Tracks6/Header"), Some(&[3, 0, 0, 0][..]));
        assert_eq!(back.stream("/Big/Data").map(<[u8]>::len), Some(9000));
    }

    #[test]
    fn not_a_compound_file_is_an_error() {
        assert!(patch_streams(b"hello", &[]).is_err());
    }

    /// Every corpus document, written back with no edit, is byte-identical to the original.
    #[test]
    fn corpus_unedited_write_back_is_identical() {
        let mut n = 0;
        let (pcbs, sheets) = (crate::corpus_files(&["PcbDoc"]), crate::corpus_files(&["SchDoc"]));
        if pcbs.is_empty() && sheets.is_empty() {
            coppercraft_skips::skip("corpus_unedited_write_back_is_identical", "COPPERCRAFT_CORPUS");
            return;
        }
        for path in pcbs {
            let bytes = std::fs::read(&path).unwrap();
            let doc = PcbDoc::from_bytes(&bytes).unwrap();
            assert!(pcb_doc(&doc, &bytes).unwrap() == bytes, "a corpus PcbDoc changed without an edit");
            n += 1;
        }
        for path in sheets {
            let bytes = std::fs::read(&path).unwrap();
            let doc = SchDoc::from_compound(Compound::from_bytes(&bytes).unwrap()).unwrap();
            assert!(sch_doc(&doc, &bytes).unwrap() == bytes, "a corpus SchDoc changed without an edit");
            n += 1;
        }
        println!("{n} corpus documents written back byte-identical");
    }
}
