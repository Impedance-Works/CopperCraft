//! `coppercraft-cli mcp` names the flags it takes when given another, rather than ignoring it.

use std::process::{Command, Stdio};

fn mcp(args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_coppercraft-cli")).arg("mcp").args(args).stdin(Stdio::null()).output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn an_unknown_flag_is_refused_and_the_known_ones_are_taken() {
    for args in [
        &["--alll"][..], &["--all", "extra"], &["--open", "x.ccprj"], &["--save", "x.ccprj"],
        &["--json"], &["--timing"], &["--strict"], &["--overwrite"], &["--port", "27879"],
    ] {
        let (ok, said) = mcp(args);
        assert!(!ok && ["--project", "--all", "--attach", "--port"].iter().all(|f| said.contains(f)), "{args:?}: {said}");
    }
    for args in [&[][..], &["--all"], &["--core"]] {
        let (ok, said) = mcp(args);
        assert!(ok, "{args:?}: {said}");
    }
}
