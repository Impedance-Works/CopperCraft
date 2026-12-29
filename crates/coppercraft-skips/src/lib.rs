//! Tests say when they skip, and why.

use std::io::Write;

/// Say that `test` did not run because the machine lacks `lacks`.
pub fn skip(test: &str, lacks: &str) {
    eprintln!("SKIPPED {test}: {lacks}");
    let log = std::env::var_os("COPPERCRAFT_SKIP_LOG").map(std::path::PathBuf::from);
    let no_skip = std::env::var("COPPERCRAFT_NO_SKIP").is_ok_and(|v| v == "1");
    record(test, lacks, log.as_deref(), no_skip);
}

fn record(test: &str, lacks: &str, log: Option<&std::path::Path>, no_skip: bool) {
    if no_skip {
        panic!("{test} may not skip here: {lacks}");
    }
    if let Some(path) = log {
        let line = format!("{test}\t{lacks}\n");
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = file.lock();
            let _ = file.write_all(line.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::record;

    fn temp(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("coppercraft-skips-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn a_line_is_added_to_a_file_in_the_temp_folder() {
        let path = temp("one");
        record("t", "git", Some(&path), false);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "t\tgit\n");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn two_calls_give_two_lines() {
        let path = temp("two");
        record("a", "git", Some(&path), false);
        record("b", "python3", Some(&path), false);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\tgit\nb\tpython3\n");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn many_writers_keep_lines_whole() {
        let path = temp("many");
        let lacks = "missing tool ".repeat(20);
        std::thread::scope(|scope| {
            for i in 0..8 {
                let (path, lacks) = (&path, &lacks);
                scope.spawn(move || {
                    for j in 0..25 {
                        record(&format!("test-{i}-{j}"), lacks.as_str(), Some(path.as_path()), false);
                    }
                });
            }
        });
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 200);
        assert!(lines.iter().all(|line| line.starts_with("test-") && line.ends_with(lacks.as_str())));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    #[should_panic(expected = "t may not skip here: git")]
    fn the_flag_panics() {
        record("t", "git", None, true);
    }
}
