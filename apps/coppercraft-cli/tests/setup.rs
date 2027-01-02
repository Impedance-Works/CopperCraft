//! `mcp setup` in a home folder of the test's own, with tools that only write down how they were called.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("coppercraft-cli-setup-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        Self(dir)
    }

    /// A tool that refuses to remove what it does not have, as the real ones do.
    fn program(&self, name: &str) {
        let path = self.0.join("bin").join(name);
        std::fs::write(&path, format!("#!/bin/sh\necho \"$*\" >> {}/{name}.calls\n[ \"$2\" != remove ]\n", self.0.display())).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn write(&self, path: &str, text: &str) {
        std::fs::create_dir_all(self.0.join(path).parent().unwrap()).unwrap();
        std::fs::write(self.0.join(path), text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.0.join(path)).unwrap_or_default()
    }

    fn setup(&self, args: &[&str]) -> (bool, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_coppercraft-cli"))
            .args(["mcp", "setup"])
            .args(args)
            .env("HOME", &self.0)
            .env_remove("XDG_CONFIG_HOME")
            .env("PATH", format!("{}:/usr/bin:/bin", self.0.join("bin").display()))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (out.status.success(), [out.stdout, out.stderr].map(|t| String::from_utf8_lossy(&t).into_owned()).concat())
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

const CLI: &str = env!("CARGO_BIN_EXE_coppercraft-cli");

#[test]
fn each_tool_gets_the_server_and_gives_it_back() {
    let home = Home::new("all");
    home.program("claude");
    home.program("codex");
    let mine = "{\n  // my own\n  \"mcpServers\": {\"other\": {\"command\": \"x\"}}\n}\n";
    home.write(".cursor/mcp.json", mine);
    home.write(".config/opencode/opencode.jsonc", "{\"model\": \"m\"}");

    // Nobody to ask: it shows the changes and makes none.
    let (ok, said) = home.setup(&[]);
    assert!(!ok && said.contains("--yes") && said.contains("Cursor: add mcpServers.coppercraft"), "{said}");
    assert_eq!((home.read(".cursor/mcp.json").as_str(), home.read("claude.calls").as_str()), (mine, ""));

    let (ok, said) = home.setup(&["--yes"]);
    assert!(ok && !said.contains("Gemini") && !said.contains("VS Code"), "{said}");
    assert_eq!(home.read("claude.calls"), format!("mcp remove --scope user coppercraft\nmcp add --scope user coppercraft -- {CLI} mcp\n"));
    assert_eq!(home.read("codex.calls"), format!("mcp remove coppercraft\nmcp add coppercraft -- {CLI} mcp\n"));
    let cursor = home.read(".cursor/mcp.json");
    assert!(cursor.contains("// my own") && cursor.contains("\"other\": {\"command\": \"x\"}") && cursor.contains(CLI), "{cursor}");
    assert!(home.read(".config/opencode/opencode.jsonc").contains("\"type\": \"local\""));
    assert!(std::fs::read_dir(home.0.join(".cursor")).unwrap().count() == 1, "a temporary file stayed");

    let (_, said) = home.setup(&["--yes", "--tool", "cursor"]);
    assert!(said.contains("Cursor: is already set up"), "{said}");
    let (ok, said) = home.setup(&["--yes", "--remove", "--tool", "cursor", "--tool", "opencode"]);
    assert!(ok, "{said}");
    assert!(!home.read(".cursor/mcp.json").contains("coppercraft") && home.read(".cursor/mcp.json").contains("// my own"));
}

#[test]
fn a_file_it_cannot_read_is_left_alone() {
    let home = Home::new("broken");
    home.write(".cursor/mcp.json", "{ broken");
    let (ok, said) = home.setup(&["--yes"]);
    assert!(!ok && said.contains("left alone") && said.contains("add to") && said.contains("\"mcpServers\""), "{said}");
    assert_eq!(home.read(".cursor/mcp.json"), "{ broken");
}

#[test]
fn a_new_file_keeps_to_its_link() {
    let home = Home::new("link");
    home.write("dotfiles/mcp.json", "{}");
    std::fs::create_dir_all(home.0.join(".cursor")).unwrap();
    std::os::unix::fs::symlink(home.0.join("dotfiles/mcp.json"), home.0.join(".cursor/mcp.json")).unwrap();
    assert!(home.setup(&["--yes"]).0);
    assert!(std::fs::symlink_metadata(home.0.join(".cursor/mcp.json")).unwrap().is_symlink());
    assert!(home.read("dotfiles/mcp.json").contains(CLI));
}

#[test]
fn a_tool_named_before_its_first_start_gets_its_folder() {
    let home = Home::new("first");
    let (ok, said) = home.setup(&["--yes", "--tool", "cursor"]);
    assert!(ok && home.read(".cursor/mcp.json").contains(CLI), "{said}");
}

#[test]
fn a_private_file_stays_private() {
    let home = Home::new("private");
    home.write(".cursor/mcp.json", "{}");
    let path = home.0.join(".cursor/mcp.json");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(home.setup(&["--yes"]).0);
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn a_file_of_only_comments_keeps_them() {
    let home = Home::new("comments");
    home.write(".cursor/mcp.json", "// mine");
    let (ok, said) = home.setup(&["--yes", "--tool", "cursor"]);
    assert!(ok, "{said}");
    let text = home.read(".cursor/mcp.json");
    assert!(text.starts_with("// mine\n{") && text.contains(CLI), "{text}");
}

#[test]
fn print_shows_every_supported_tool() {
    let home = Home::new("print");
    let (ok, said) = home.setup(&["--print"]);
    assert!(ok, "{said}");
    for title in ["Claude Code", "Claude Desktop", "Codex", "Cursor", "VS Code", "Gemini CLI", "opencode"] {
        assert!(said.contains(title), "{title} is missing: {said}");
    }
}

#[test]
fn no_tool_and_a_wrong_name_say_what_to_do() {
    let home = Home::new("none");
    let (ok, said) = home.setup(&["--yes"]);
    assert!(!ok && said.contains("--print"), "{said}");
    let (ok, said) = home.setup(&["--tool", "nope"]);
    assert!(!ok && said.contains("claude-code"), "{said}");
    let (ok, said) = home.setup(&["--print"]);
    assert!(ok && said.contains("claude mcp add --scope user coppercraft --") && Path::new(CLI).is_file(), "{said}");
}
