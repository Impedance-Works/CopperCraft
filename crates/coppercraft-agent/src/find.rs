//! Finding the person's agent program. A desktop app often starts without the shell's PATH, so the
//! usual install folders are searched too. Whether it is signed in is for the program to say when
//! it starts: nothing of its login is read here. Folder list from SolidCraft's
//! `agent_chat/discover.rs` (MIT OR Apache-2.0).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const NAME: &str = "Claude Code";
/// The line that installs it.
pub const INSTALL: &str = "npm install -g @agentclientprotocol/claude-agent-acp";
/// The line that signs it in.
pub const SIGN_IN: &str = "claude auth login";

const PROGRAMS: [&str; 2] = ["claude-agent-acp", "claude-code-acp"];

#[cfg(windows)]
pub const NO_WINDOW: u32 = 0x0800_0000;

/// The agent's command line, or none when it is not installed.
pub fn agent() -> Option<Vec<String>> {
    agent_in(&folders(&|k| std::env::var_os(k), cfg!(windows)))
}

fn agent_in(dirs: &[PathBuf]) -> Option<Vec<String>> {
    let ends: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    let all = PROGRAMS.iter().flat_map(|p| dirs.iter().flat_map(move |d| ends.iter().map(move |e| d.join(format!("{p}{e}")))));
    all.into_iter().find(|p| p.is_file()).map(|p| vec![p.to_string_lossy().into_owned()])
}

/// PATH, then where npm, Homebrew, nvm, Volta and bun put programs.
fn folders(var: &dyn Fn(&str) -> Option<OsString>, windows: bool) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = var("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let path = |k: &str| var(k).map(PathBuf::from);
    if let Some(p) = path("NPM_CONFIG_PREFIX") {
        dirs.push(if windows { p } else { p.join("bin") });
    }
    if let Some(home) = path(if windows { "USERPROFILE" } else { "HOME" }) {
        dirs.extend([".local/bin", ".npm-global/bin", ".npm-packages/bin", ".volta/bin", ".bun/bin", "bin"].map(|d| home.join(d)));
        let mut nodes: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(home.join(".nvm/versions/node")).into_iter().flatten().flatten()
            .map(|e| (e.file_name().to_string_lossy().trim_start_matches('v').split('.').filter_map(|n| n.parse().ok()).collect(), e.path().join("bin"))).collect();
        nodes.sort_by(|a, b| b.cmp(a));
        dirs.extend(nodes.into_iter().map(|n| n.1));
    }
    if windows {
        dirs.extend(path("APPDATA").map(|d| d.join("npm")));
        dirs.extend(path("ProgramFiles").map(|d| d.join("nodejs")));
        dirs.extend(path("NVM_SYMLINK"));
    } else {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/home/linuxbrew/.linuxbrew/bin", "/usr/bin"].map(PathBuf::from));
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| d.is_absolute() && seen.insert(d.clone()));
    dirs
}

/// `program`, started with the folders searched above on its PATH: npm programs look for `node`
/// there.
pub(crate) fn command(program: &Path) -> Command {
    let script = cfg!(windows) && program.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    let mut cmd = if script {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(program);
        c
    } else {
        Command::new(program)
    };
    let mut dirs = folders(&|k| std::env::var_os(k), cfg!(windows));
    // The Node it was installed with, before any other.
    if let Some(own) = program.parent().filter(|p| p.is_absolute()) {
        dirs.insert(0, own.to_path_buf());
    }
    if let Ok(path) = std::env::join_paths(dirs) {
        cmd.env("PATH", path);
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, NO_WINDOW);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_agent_of_the_newest_node_without_a_shell_path() {
        let home = std::env::temp_dir().join(format!("cc-agent-find-{}", std::process::id()));
        let bin = |v: &str| home.join(".nvm/versions/node").join(v).join("bin");
        for v in ["v8.1.0", "v22.3.0"] {
            std::fs::create_dir_all(bin(v)).unwrap();
            std::fs::write(bin(v).join(if cfg!(windows) { "claude-agent-acp.cmd" } else { "claude-agent-acp" }), "").unwrap();
        }
        let h = home.clone();
        let var = move |k: &str| matches!(k, "HOME" | "USERPROFILE").then(|| h.clone().into_os_string());
        let dirs: Vec<PathBuf> = folders(&var, cfg!(windows)).into_iter().filter(|d| d.starts_with(&home)).collect();
        let found = agent_in(&dirs).unwrap();
        assert!(Path::new(&found[0]).starts_with(bin("v22.3.0")), "{found:?}");
        assert_eq!(agent_in(&[home.join("nothing")]), None);
        std::fs::remove_dir_all(&home).unwrap();
    }
}
