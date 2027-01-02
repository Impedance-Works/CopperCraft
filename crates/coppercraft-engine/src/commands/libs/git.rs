//! System git for library repositories: it never asks for a password and never forces a push.

use coppercraft_vcs::redact;
pub(crate) use coppercraft_vcs::{hide, shown};
use std::ffi::OsStr;
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

type Out<T> = Result<T, String>;

/// How long a server may take for one answer. Longer in test builds, which run on busy machines.
pub(crate) const LIMIT: Duration = Duration::from_secs(if cfg!(debug_assertions) { 300 } else { 30 });
/// How long a whole library may take to come or go, once its server has answered: it can hold
/// many 3D models.
pub(super) const TRANSFER: Duration = Duration::from_secs(600);

/// Run system git (never prompting for a password), returning stdout or its first error line.
pub(crate) fn git(dir: Option<&Path>, args: &[&str]) -> Out<String> {
    git_output(dir, args, None).map(|text| text.trim().to_string())
}

pub(crate) fn git_output(dir: Option<&Path>, args: &[&str], index: Option<&Path>) -> Out<String> {
    let env: Vec<_> = index.iter().map(|i| ("GIT_INDEX_FILE", i.as_os_str())).collect();
    String::from_utf8(git_bytes(dir, args, &env, None)?).map_err(|_| "Git returned a non-UTF-8 path or result".into())
}

/// [`git`] with these environment variables.
pub(crate) fn git_env(dir: &Path, args: &[&str], env: &[(&str, &OsStr)]) -> Out<String> {
    git_bytes(Some(dir), args, env, None).map(|out| String::from_utf8_lossy(&out).trim().to_string())
}

/// Git's stdout as it is, with `input` on its stdin.
pub(crate) fn git_bytes(dir: Option<&Path>, args: &[&str], env: &[(&str, &OsStr)], input: Option<&[u8]>) -> Out<Vec<u8>> {
    let mut c = command(dir, args);
    c.envs(env.iter().copied());
    if let Some(input) = input {
        let file = || -> std::io::Result<std::fs::File> {
            let mut f = tempfile::tempfile()?;
            f.write_all(input)?;
            f.rewind()?;
            Ok(f)
        };
        c.stdin(file().map_err(|e| format!("cannot write a temporary file: {e}"))?);
    }
    said(c.output().map_err(|e| missing(&e))?, args)
}

/// [`git`] that talks to a server: stopped with everything it started when it takes longer than
/// `limit`. `about` are the addresses it may name, whose secrets are kept out of the error.
pub(crate) fn git_within(dir: Option<&Path>, args: &[&str], about: &[&str], limit: Duration) -> Out<String> {
    let mut c = command(dir, args);
    c.stdin(Stdio::null());
    said(within(c, limit)?, about).map(|out| String::from_utf8_lossy(&out).trim().to_string())
}

/// Whether this is the error of a git that was stopped for taking too long.
pub(crate) fn too_long(error: &str) -> bool {
    error.contains(STOPPED)
}

const STOPPED: &str = "so git was stopped";

fn command(dir: Option<&Path>, args: &[&str]) -> Command {
    let mut c = Command::new("git");
    if let Some(d) = dir {
        c.arg("-C").arg(d);
    }
    c.args(args).env("GIT_TERMINAL_PROMPT", "0");
    c
}

fn missing(e: &std::io::Error) -> String {
    format!("cannot run git ({e}); install git and try again")
}

/// Its stdout, or its first line of complaint.
fn said(out: Output, about: &[&str]) -> Out<Vec<u8>> {
    if out.status.success() {
        return Ok(out.stdout);
    }
    let err = about.iter().fold(String::from_utf8_lossy(&out.stderr).into_owned(), |e, a| hide(&e, a));
    // A push starts its complaint with where it was going, which says nothing about why.
    Err(err.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("To ")).map_or_else(|| "git failed".into(), redact))
}

fn within(mut c: Command, limit: Duration) -> Out<Output> {
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    // A group of its own, so that the programs it starts can be stopped with it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let start = Instant::now();
    let mut child = c.spawn().map_err(|e| missing(&e))?;
    let (tx, rx) = channel();
    let read = |n: usize, pipe: Option<Box<dyn Read + Send>>| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut all = vec![];
            let _ = pipe.map(|mut p| p.read_to_end(&mut all));
            let _ = tx.send((n, all));
        });
    };
    read(0, child.stdout.take().map(|p| Box::new(p) as _));
    read(1, child.stderr.take().map(|p| Box::new(p) as _));
    // The pipes close when git and what it started are done with them.
    let mut got = [vec![], vec![]];
    for _ in 0..2 {
        match rx.recv_timeout(limit.saturating_sub(start.elapsed())) {
            Ok((n, all)) => got[n] = all,
            // Something git started can keep a pipe open after git is done.
            Err(_) => match child.try_wait() {
                Ok(Some(_)) => break,
                _ => return Err(late(child, limit)),
            },
        }
    }
    loop {
        match child.try_wait() {
            Ok(Some(status)) => { let [stdout, stderr] = got; return Ok(Output { status, stdout, stderr }) }
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(5)),
            _ => return Err(late(child, limit)),
        }
    }
}

fn late(mut child: Child, limit: Duration) -> String {
    #[cfg(unix)]
    if let Ok(group) = i32::try_from(child.id()) {
        let _ = nix::sys::signal::killpg(nix::unistd::Pid::from_raw(group), nix::sys::signal::Signal::SIGKILL);
    }
    #[cfg(windows)]
    let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let _ = (child.kill(), child.wait());
    format!("the server did not finish answering within {} seconds, {STOPPED}", limit.as_secs().max(1))
}

/// The arguments that give a commit the user's own git identity, or CopperCraft's when git has none.
pub(crate) fn identity(dir: &Path) -> Vec<&'static str> {
    if git(Some(dir), &["config", "user.email"]).is_err() { vec!["-c", "user.name=CopperCraft", "-c", "user.email=library@coppercraft.invalid"] } else { vec![] }
}

/// Write a commit of `tree` on `parent`, signed when the user's git signs its commits.
pub(crate) fn commit_tree(dir: &Path, tree: &str, parent: &str, message: &str) -> Out<String> {
    let mut args = identity(dir);
    args.extend(["commit-tree", tree, "-p", parent, "-m", message]);
    if git(Some(dir), &["config", "--bool", "commit.gpgSign"]).is_ok_and(|value| value == "true") {
        args.push("-S");
    }
    git(Some(dir), &args)
}

/// The repository's default branch, as last fetched.
pub(crate) fn default_branch(dir: &Path) -> Out<String> {
    git(Some(dir), &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]).map(|h| h.trim_start_matches("origin/").to_string())
}

/// The commit `branch` was at when last fetched, if the repository has it.
pub(crate) fn branch_tip(dir: &Path, branch: &str) -> Option<String> {
    git(Some(dir), &["rev-parse", "--verify", "--quiet", &format!("refs/remotes/origin/{branch}^{{commit}}")]).ok()
}

/// Send commit `rev` of the checkout `dir` to `branch` of `url`, its origin. Git refuses when the
/// branch has a commit that `rev` does not follow. A local working folder with the branch checked
/// out takes the commit by fast-forward instead.
pub(crate) fn push(dir: &Path, url: &str, rev: &str, branch: &str) -> Out<()> {
    let Err(e) = git_within(Some(dir), &["push", "-q", "--no-follow-tags", "origin", &format!("{rev}:refs/heads/{branch}")], &[url], TRANSFER) else { return Ok(()) };
    if into_working_folder(dir, url, rev, branch) { Ok(()) } else { Err(e) }
}

/// Bring commit `rev` of `dir` into `url`, when that is a folder on this computer with `branch`
/// checked out and no changes of its own: git takes no push there.
pub(crate) fn into_working_folder(dir: &Path, url: &str, rev: &str, branch: &str) -> bool {
    let work = Path::new(url);
    work.join(".git").exists()
        && git(Some(work), &["symbolic-ref", "--short", "HEAD"]).is_ok_and(|b| b == branch)
        && git(Some(work), &["status", "--porcelain", "--untracked-files=no"]).is_ok_and(|st| st.is_empty())
        && git(Some(work), &["fetch", "-q", "--no-tags", &dir.to_string_lossy(), rev]).is_ok()
        && git(Some(work), &["merge", "-q", "--ff-only", rev]).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that takes the connection and never says a word.
    #[test]
    fn a_silent_server_is_given_up_on() {
        let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://sam:hunter2@{}/a.git", server.local_addr().unwrap());
        let start = Instant::now();
        let e = git_within(None, &["ls-remote", "--", &url], &[&url], Duration::from_secs(1)).unwrap_err();
        assert!(too_long(&e) && start.elapsed() < Duration::from_secs(10), "{e}");
    }

    /// It looks for signs of life, not for the process: one that was stopped keeps its number until
    /// its parent asks after it, which nothing does in a small container.
    #[cfg(unix)]
    #[test]
    fn what_git_started_is_stopped_with_it() {
        let mark = std::env::temp_dir().join(format!("coppercraft-git-late-{}", std::process::id()));
        let alias = format!("alias.wait=!sh -c 'for i in $(seq 2000); do echo $i >> \"{}\"; sleep 0.05; done & wait'", mark.display());
        // A busy computer can take longer than the first limit to start it at all.
        for limit in [2, 8, 32] {
            assert!(too_long(&git_within(None, &["-c", &alias, "wait"], &[], Duration::from_secs(limit)).unwrap_err()));
            if mark.exists() {
                break;
            }
        }
        let written = || std::fs::metadata(&mark).unwrap().len();
        let before = written();
        std::thread::sleep(Duration::from_millis(500));
        let after = written();
        let _ = std::fs::remove_file(&mark);
        assert!(before > 0 && after == before, "what git started goes on: {before} then {after} bytes");
    }

    #[test]
    fn a_quick_git_gives_its_output_and_its_error() {
        assert!(git_within(None, &["--version"], &[], Duration::from_secs(20)).unwrap().starts_with("git version"));
        assert!(!too_long(&git_within(None, &["no-such-command"], &[], Duration::from_secs(20)).unwrap_err()));
    }
}
