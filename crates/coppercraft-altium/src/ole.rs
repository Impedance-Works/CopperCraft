//! The OLE compound file around every Altium binary document: a tree of named streams.
//! We read every stream into memory in file order and write them back in the same order.

use std::io::{Read, Write};
use std::path::Path;

/// One stream: its full path inside the compound file ("/FileHeader", "/Board6/Data").
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub path: String,
    pub data: Vec<u8>,
}

/// All streams of a compound file, plus the storage (folder) paths so empty ones survive.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Compound {
    pub storages: Vec<String>,
    pub streams: Vec<Stream>,
}

impl Compound {
    pub fn read(path: &Path) -> crate::Result<Self> {
        Self::from_bytes(&std::fs::read(path)?)
    }

    pub fn from_bytes(bytes: &[u8]) -> crate::Result<Self> {
        let mut file = cfb::CompoundFile::open(std::io::Cursor::new(bytes))?;
        let entries: Vec<(String, bool)> = file.walk().map(|e| (e.path().to_string_lossy().replace('\\', "/"), e.is_stream())).collect();
        let mut out = Compound::default();
        // No two streams share bytes in an honest file, so together they are no longer than it.
        let mut left = bytes.len() as u64;
        for (path, is_stream) in entries {
            if path == "/" {
                continue;
            }
            if is_stream {
                let mut data = Vec::new();
                file.open_stream(&path)?.take(left + 1).read_to_end(&mut data)?;
                left = left.checked_sub(data.len() as u64).ok_or_else(|| crate::Error::Format { stream: path.clone(), at: 0, msg: "the file's streams are longer than the file, so it is damaged: save it again in Altium, or get a new copy".into() })?;
                out.streams.push(Stream { path, data });
            } else {
                out.storages.push(path);
            }
        }
        Ok(out)
    }

    pub fn stream(&self, path: &str) -> Option<&[u8]> {
        self.streams.iter().find(|s| s.path == path).map(|s| s.data.as_slice())
    }

    pub fn stream_mut(&mut self, path: &str) -> Option<&mut Vec<u8>> {
        self.streams.iter_mut().find(|s| s.path == path).map(|s| &mut s.data)
    }

    pub fn to_bytes(&self) -> crate::Result<Vec<u8>> {
        let mut file = cfb::CompoundFile::create(std::io::Cursor::new(Vec::new()))?;
        for s in &self.storages {
            file.create_storage_all(s)?;
        }
        for s in &self.streams {
            if let Some(parent) = Path::new(&s.path).parent().filter(|p| p != &Path::new("/")) {
                file.create_storage_all(parent)?;
            }
            file.create_stream(&s.path)?.write_all(&s.data)?;
        }
        file.flush()?;
        Ok(file.into_inner().into_inner())
    }

    pub fn write(&self, path: &Path) -> crate::Result<()> {
        std::fs::write(path, self.to_bytes()?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Directory entries that all name the same data would unpack a small file to any size.
    #[test]
    fn streams_that_share_their_data_are_refused() {
        let streams = (0..8u8).map(|i| Stream { path: format!("/S{i}"), data: vec![i; if i == 0 { 400_000 } else { 5_000 }] }).collect();
        let mut bytes = Compound { streams, ..Default::default() }.to_bytes().unwrap();
        assert_eq!(Compound::from_bytes(&bytes).unwrap().streams.len(), 8);
        // An entry is 128 bytes: the name in UTF-16 first, the first sector at 116, the length at 120.
        let entry = |b: &[u8], i: u8| b.windows(6).position(|w| w == [b'S', 0, b'0' + i, 0, 0, 0]).unwrap() + 116;
        let from = entry(&bytes, 0);
        for i in 1..8 {
            let to = entry(&bytes, i);
            bytes.copy_within(from..from + 12, to);
        }
        let e = Compound::from_bytes(&bytes).unwrap_err().to_string();
        assert!(e.contains("longer than the file") && e.contains("save it again"), "{e}");
    }

    /// Every corpus file's streams survive a write and re-read unchanged.
    #[test]
    fn corpus_streams_round_trip() {
        let files = crate::corpus_files(&["SchDoc", "SchLib", "PcbDoc", "PcbLib"]);
        if files.is_empty() {
            coppercraft_skips::skip("corpus_streams_round_trip", "COPPERCRAFT_CORPUS");
            return;
        }
        for path in files {
            let a = Compound::read(&path).unwrap();
            let b = Compound::from_bytes(&a.to_bytes().unwrap()).unwrap();
            assert_eq!(a.streams.len(), b.streams.len(), "{path:?}");
            for (x, y) in a.streams.iter().zip(&b.streams) {
                assert_eq!(x.path, y.path);
                assert!(x.data == y.data, "{path:?} {}", x.path);
            }
        }
    }
}
