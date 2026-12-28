//! Push and pull through a bare repository in a temp folder (never a real server): two clones
//! move different parts and merge clean, then move the same part and get a per-object conflict.

use coppercraft_engine::Session;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> bool {
    Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).current_dir(dir).output().unwrap().status.success()
}

fn open(file: &Path) -> Session {
    let mut s = coppercraft_engine::session();
    s.run("project.open", json!({"path": file})).unwrap();
    s
}

/// One command through this build's coppercraft-cli, so git's merge driver is this build too.
fn cli(file: &Path, id: &str, params: Value) -> Result<Value, String> {
    let out = Command::new(env!("CARGO_BIN_EXE_coppercraft-cli")).args(["do", id, &params.to_string(), "--open"]).arg(file).output().unwrap();
    if out.status.success() { Ok(serde_json::from_slice(&out.stdout).unwrap()) } else { Err(String::from_utf8_lossy(&out.stderr).into_owned()) }
}

fn at(s: &Session, designator: &str) -> (i64, i64) {
    let c = s.project.boards[0].components.iter().find(|c| c.designator == designator).unwrap();
    (c.placement.at.x, c.placement.at.y)
}

fn moved(file: &Path, designator: &str, dx: i64, message: &str) {
    let mut s = open(file);
    let (x, y) = at(&s, designator);
    s.run("pcb.component.place", json!({"board": 0, "designator": designator, "at": [x + dx, y]})).unwrap();
    s.run("vcs.commit", json!({"message": message})).unwrap();
}

#[test]
fn two_clones_push_pull_and_merge() {
    if !two_clones("false") {
        coppercraft_skips::skip("two_clones_push_pull_and_merge", "git");
    }
}

/// Issue 951: the same with the line endings Git for Windows starts with.
#[test]
fn two_clones_push_pull_and_merge_with_windows_line_endings() {
    if !two_clones("true") {
        coppercraft_skips::skip("two_clones_push_pull_and_merge_with_windows_line_endings", "git");
    }
}

fn two_clones(autocrlf: &str) -> bool {
    if Command::new("git").arg("--version").output().is_err() {
        return false;
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let dir = std::env::temp_dir().join(format!("coppercraft-cli-remote-{autocrlf}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let hub = dir.join("hub.git");
    assert!(git(&dir, &["init", "-q", "--bare", "-b", "main", "hub.git"]));

    // Alice makes the project, sets the remote and pushes.
    let a: PathBuf = dir.join("alice").join("LED Board.ccprj");
    let script: Value = serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&script).unwrap();
    s.run("project.save", json!({"path": a})).unwrap();
    assert!(git(a.parent().unwrap(), &["checkout", "-q", "-B", "main"]) && git(a.parent().unwrap(), &["config", "core.autocrlf", autocrlf]));
    s.run("vcs.commit", json!({"message": "LED board"})).unwrap();
    let e = s.run("vcs.push", json!({})).unwrap_err().to_string();
    assert!(e.contains("no remote is set"), "{e}");
    let r = s.run("vcs.remote.set", json!({"url": hub.to_string_lossy()})).unwrap();
    assert_eq!(r["url"], hub.to_string_lossy().as_ref());
    let p = s.run("vcs.push", json!({})).unwrap();
    assert_eq!((p["branch"].as_str(), p["revisions"].as_u64()), (Some("main"), Some(1)));

    // Bob clones it.
    assert!(git(&dir, &["clone", "-q", "-c", &format!("core.autocrlf={autocrlf}"), "hub.git", "bob"]));
    let b = dir.join("bob").join("LED Board.ccprj");
    let (r1, d1) = (at(&open(&a), "R1"), at(&open(&a), "D1"));

    // Different parts: both merge clean.
    moved(&a, "R1", 1_000_000, "Move R1");
    open(&a).run("vcs.push", json!({})).unwrap();
    moved(&b, "D1", -1_000_000, "Move D1");
    let e = open(&b).run("vcs.push", json!({})).unwrap_err().to_string();
    assert!(e.contains("pull first"), "{e}");
    let pulled = cli(&b, "vcs.pull", json!({})).unwrap();
    assert_eq!(pulled["conflicts"], json!([]), "{pulled}");
    assert_eq!(pulled["fast_forward"], false);
    let mut bob = open(&b);
    assert_eq!((at(&bob, "R1"), at(&bob, "D1")), ((r1.0 + 1_000_000, r1.1), (d1.0 - 1_000_000, d1.1)));
    bob.run("vcs.push", json!({})).unwrap();
    let pulled = cli(&a, "vcs.pull", json!({})).unwrap();
    assert_eq!(pulled["fast_forward"], true, "{pulled}");
    assert_eq!(at(&open(&a), "D1"), (d1.0 - 1_000_000, d1.1));
    assert_eq!(cli(&a, "vcs.pull", json!({})).unwrap()["up_to_date"], true);

    // The same part both ways: nothing changes and the conflict names it.
    moved(&a, "R1", 2_000_000, "R1 right");
    open(&a).run("vcs.push", json!({})).unwrap();
    moved(&b, "R1", -2_000_000, "R1 left");
    let pulled = cli(&b, "vcs.pull", json!({})).unwrap();
    let objects = pulled["conflicts"][0]["objects"].to_string();
    assert_eq!(pulled["conflicts"][0]["path"], "LED Board.ccpcb", "{pulled}");
    assert!(objects.contains("(R1) was changed differently on both sides"), "{objects}");
    assert_eq!(at(&open(&b), "R1"), (r1.0 - 1_000_000, r1.1));
    assert!(open(&b).run("vcs.status", json!({})).unwrap()["files"].as_array().unwrap().is_empty());
    // Taking their side settles it.
    let pulled = cli(&b, "vcs.pull", json!({"prefer": "theirs"})).unwrap();
    assert_eq!(pulled["conflicts"], json!([]), "{pulled}");
    assert_eq!(at(&open(&b), "R1"), (r1.0 + 3_000_000, r1.1));
    let _ = std::fs::remove_dir_all(&dir);
    true
}

/// Issue 679.4: a project kept with plain git has no merge driver set up. A pull sets it up in
/// the clone's own git folder, so it merges object by object and no file changes for the pull
/// to trip over.
#[test]
fn a_pull_sets_up_the_merge_driver_without_touching_the_work_tree() {
    if Command::new("git").arg("--version").output().is_err() {
        coppercraft_skips::skip("a_pull_sets_up_the_merge_driver_without_touching_the_work_tree", "git");
        return;
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let dir = std::env::temp_dir().join(format!("coppercraft-cli-plain-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("alice/hw")).unwrap();
    assert!(git(&dir, &["init", "-q", "--bare", "-b", "main", "hub.git"]));
    let alice = dir.join("alice");
    assert!(git(&alice, &["init", "-q", "-b", "main"]));
    let a = alice.join("hw/LED Board.ccprj");
    let script: Value = serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&script).unwrap();
    // Written and committed without CopperCraft's commands, as an older version or a script would.
    coppercraft_model::file::save(&s.project, &a).unwrap();
    let plain = |d: &Path, message: &str| assert!(git(d, &["add", "."]) && git(d, &["commit", "-q", "-m", message]));
    plain(&alice, "LED board");
    assert!(git(&alice, &["remote", "add", "origin", &hub_of(&dir)]) && git(&alice, &["push", "-q", "-u", "origin", "main"]));
    assert!(git(&dir, &["clone", "-q", "hub.git", "bob"]));
    let b = dir.join("bob/hw/LED Board.ccprj");
    assert!(!dir.join("bob/.gitattributes").exists() && !dir.join("bob/hw/.gitattributes").exists());

    // C1 and D1 are neighbouring lines of the board: git's own line merge conflicts.
    let nudge = |file: &Path, designator: &str, dx: i64| {
        let mut s = open(file);
        let (x, y) = at(&s, designator);
        s.run("pcb.component.place", json!({"board": 0, "designator": designator, "at": [x + dx, y]})).unwrap();
        coppercraft_model::file::save(&s.project, file).unwrap();
    };
    let (c1, d1) = (at(&open(&a), "C1"), at(&open(&a), "D1"));
    nudge(&a, "C1", 1_000_000);
    plain(&alice, "Move C1");
    assert!(git(&alice, &["push", "-q"]));
    nudge(&b, "D1", -2_000_000);
    plain(&dir.join("bob"), "Move D1");

    let pulled = cli(&b, "vcs.pull", json!({})).unwrap();
    assert_eq!(pulled["conflicts"], json!([]), "{pulled}");
    assert_eq!((at(&open(&b), "C1"), at(&open(&b), "D1")), ((c1.0 + 1_000_000, c1.1), (d1.0 - 2_000_000, d1.1)));
    let status = Command::new("git").args(["status", "--porcelain"]).current_dir(dir.join("bob")).output().unwrap();
    assert!(status.stdout.is_empty(), "{}", String::from_utf8_lossy(&status.stdout));
    let attr = Command::new("git").args(["check-attr", "merge", "--", "hw/LED Board.ccpcb"]).current_dir(dir.join("bob")).output().unwrap();
    assert!(String::from_utf8_lossy(&attr.stdout).trim().ends_with(": coppercraft"), "{}", String::from_utf8_lossy(&attr.stdout));
    let _ = std::fs::remove_dir_all(&dir);
}

fn hub_of(dir: &Path) -> String {
    dir.join("hub.git").to_string_lossy().into_owned()
}
