//! Finding the public Altium projects the bench scripts fetch, and copying one to scratch safely.

use std::path::{Component, Path, PathBuf};

fn refused(message: impl Into<String>) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, message.into())
}

pub fn bench_root() -> Option<PathBuf> {
    std::env::var_os("COPPERCRAFT_BENCH").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/coppercraft-bench")))
}

pub fn public_project(root: &Path, relative: &str) -> std::io::Result<Option<PathBuf>> {
    let names: Vec<_> = Path::new(relative)
        .components()
        .map(|c| match c {
            Component::Normal(name) => Ok(name),
            _ => Err(refused(format!("{relative:?} is not a plain relative path"))),
        })
        .collect::<std::io::Result<_>>()?;
    if names.is_empty() {
        return Err(refused(format!("{relative:?} is not a plain relative path")));
    }
    let root_meta = match std::fs::symlink_metadata(root) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if root_meta.file_type().is_symlink() {
        return Err(refused(format!("{} is a symbolic link", root.display())));
    }
    if !root_meta.is_dir() {
        return Ok(None);
    }
    let mut at = root.to_path_buf();
    for (i, name) in names.iter().enumerate() {
        at.push(Path::new(*name));
        let meta = match std::fs::symlink_metadata(&at) {
            Ok(meta) => meta,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => return Ok(None),
            Err(e) => return Err(e),
        };
        if meta.file_type().is_symlink() {
            return Err(refused(format!("{} is a symbolic link", at.display())));
        }
        if i + 1 == names.len() {
            return Ok(meta.is_file().then_some(at));
        }
        if !meta.is_dir() {
            return Ok(None);
        }
    }
    Ok(None)
}

pub fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    let root = std::fs::symlink_metadata(from)?;
    if root.file_type().is_symlink() {
        return Err(refused(format!("{} is a symbolic link", from.display())));
    }
    if !root.is_dir() {
        return Err(refused(format!("{} is not a folder", from.display())));
    }
    copy_folder(from, to)
}

fn copy_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        if e.file_name().to_string_lossy() == ".git" {
            continue;
        }
        let (p, q) = (e.path(), to.join(e.file_name()));
        let kind = std::fs::symlink_metadata(&p)?.file_type();
        if kind.is_symlink() {
            return Err(refused(format!("{} is a symbolic link", p.display())));
        } else if kind.is_dir() {
            copy_folder(&p, &q)?;
        } else if kind.is_file() {
            std::fs::copy(&p, &q)?;
        } else {
            return Err(refused(format!("{} is not a regular file or folder", p.display())));
        }
    }
    Ok(())
}
