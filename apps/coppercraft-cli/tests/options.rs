//! Mistyped options are refused, and `--name value` may also be written `--name=value`.

use std::process::Command;

fn cli(dir: &std::path::Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_coppercraft-cli")).args(args).env("HOME", dir).env("APPDATA", dir).env("XDG_DATA_HOME", dir).output().unwrap();
    (out.status.success(), [out.stdout, out.stderr].map(|t| String::from_utf8_lossy(&t).into_owned()).concat())
}

#[test]
fn a_mistyped_option_is_refused_not_ignored() {
    let dir = std::env::temp_dir().join(format!("coppercraft-cli-options-bad-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("steps.json");
    std::fs::write(&script, r#"[{"command":"project.new","params":{"name":"X"}}]"#).unwrap();
    let (ok, said) = cli(&dir, &["run", &script.to_string_lossy(), "--stirct"]);
    assert!(!ok && said.contains("--stirct"), "{said}");
    let (ok, said) = cli(&dir, &["run", "--stirct", &script.to_string_lossy()]);
    assert!(!ok && said.contains("does not take `--stirct`"), "{said}");
    let (ok, said) = cli(&dir, &["do", "pcb.drc", "--stirct"]);
    assert!(!ok && said.contains("does not take `--stirct`"), "{said}");
    let (ok, said) = cli(&dir, &["compare", "a", "b", "--stirct"]);
    assert!(!ok && said.contains("does not take `--stirct`"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_option_may_be_written_with_an_equals_sign() {
    let dir = std::env::temp_dir().join(format!("coppercraft-cli-options-equals-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Board.ccprj");
    let save = format!("--save={}", file.display());
    let (ok, said) = cli(&dir, &["do", "sch.sheet.add", r#"{"name":"Main"}"#, &save]);
    assert!(ok, "{said}");
    assert!(file.is_file(), "the project was not saved: {said}");
    let _ = std::fs::remove_dir_all(&dir);
}
