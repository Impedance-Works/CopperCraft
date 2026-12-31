//! A test that prints that it skipped must say so through `skip`, so `COPPERCRAFT_NO_SKIP` catches it.

use std::path::{Path, PathBuf};

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() && !path.file_name().is_some_and(|name| name == "target" || name == ".git") {
            sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn is_test_source(path: &Path, text: &str) -> bool {
    path.components().any(|part| part.as_os_str() == "tests")
        || path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.contains("test"))
        || text.contains("#[test]")
}

/// The words inside the string literals of a print on this line, when it has one.
fn printed(line: &str) -> Option<String> {
    let at = ["println!(", "eprintln!(", "print!(", "eprint!("].into_iter().filter_map(|call| line.find(call)).min()?;
    let mut quoted = false;
    let mut escaped = false;
    let mut text = String::new();
    for c in line[at..].chars() {
        if escaped {
            escaped = false;
        } else if c == '\\' && quoted {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        } else if quoted {
            text.push(c);
        }
    }
    Some(text)
}

fn says_skip(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    ["skipped", "skipping", "skip"].into_iter().any(|word| {
        lower.match_indices(word).any(|(at, _)| {
            let start = at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
            let end = at + word.len();
            start && (end == bytes.len() || !bytes[end].is_ascii_alphanumeric())
        })
    })
}

#[test]
fn a_print_that_says_it_skipped_returns_through_skip() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
    let mut files = vec![];
    for top in ["crates", "apps"] {
        sources(&root.join(top), &mut files);
    }
    let mut bad = vec![];
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        if !is_test_source(&path, &text) {
            continue;
        }
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") || line.contains("skip(") {
                continue;
            }
            let Some(words) = printed(line) else { continue };
            if !says_skip(&words) {
                continue;
            }
            let returns = line.contains("return")
                || lines[i + 1..]
                    .iter()
                    .map(|next| next.trim())
                    .find(|next| !next.is_empty() && !next.starts_with("//"))
                    .is_some_and(|next| !next.contains("skip(") && next.contains("return"));
            if returns {
                bad.push(format!("{}:{}: {}", path.strip_prefix(root).unwrap_or(path.as_path()).display(), i + 1, line.trim()));
            }
        }
    }
    assert!(bad.is_empty(), "a print that says skipped/skipping is followed by a return without coppercraft_skips::skip:\n{}", bad.join("\n"));
}
