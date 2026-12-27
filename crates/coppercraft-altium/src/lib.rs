//! Lossless Altium file codecs. Every record keeps its raw bytes: decoding gives typed views of
//! the fields we understand, and encoding re-emits untouched records byte for byte, so files we
//! only partly understand still round-trip.

pub mod compare;
pub mod ole;
pub mod patch;
pub mod pcb;
pub mod sch;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("{stream}: {msg} at byte {at}")]
    Format { stream: String, at: usize, msg: String },
    #[error("{what} unpacks to more than {mb} MB, so it may be damaged or made to fill the memory: get a new copy of it")]
    TooLarge { what: String, mb: usize },
}

pub type Result<T> = std::result::Result<T, Error>;

/// The most that one Altium document, or the packed parts of one together (its STEP models, its
/// pictures), may unpack to. Deflate can pack a gigabyte into a megabyte, so a small file could
/// fill the memory. The largest public project has 86 MB in all its documents.
pub const MAX_UNPACKED: usize = 1 << 30;

/// All that `r` unpacks, or an error naming `what` when that is more than `max` bytes
/// ([`MAX_UNPACKED`], or what is left of it).
pub fn read_unpacked(r: impl std::io::Read, what: &str, max: usize) -> Result<Vec<u8>> {
    let mut out = vec![];
    std::io::Read::read_to_end(&mut r.take(max as u64 + 1), &mut out)?;
    if out.len() > max { Err(Error::TooLarge { what: what.into(), mb: max >> 20 }) } else { Ok(out) }
}

/// The folder of local test designs that `COPPERCRAFT_CORPUS` names. They are never copied into this
/// repo; tests that need them skip when it is not set.
pub fn corpus_dir() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("COPPERCRAFT_CORPUS").map(std::path::PathBuf::from)?;
    dir.is_dir().then_some(dir)
}

/// Corpus files with one of `exts` (case-insensitive, without the dot), sorted.
pub fn corpus_files(exts: &[&str]) -> Vec<std::path::PathBuf> {
    let Some(dir) = corpus_dir() else { return vec![] };
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| exts.iter().any(|x| x.eq_ignore_ascii_case(e))))
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_more_is_unpacked_than_the_limit() {
        let read = |n: usize| super::read_unpacked(std::io::Read::take(std::io::repeat(7), n as u64), "Main.SchDoc", 2 << 20);
        assert_eq!(read(2 << 20).unwrap().len(), 2 << 20);
        let e = read((2 << 20) + 1).unwrap_err().to_string();
        assert!(e.starts_with("Main.SchDoc unpacks to more than 2 MB") && e.contains("get a new copy"), "{e}");
    }
}
