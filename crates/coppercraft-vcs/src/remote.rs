//! A shared copy of the project on a server (or another folder): push revisions to it, pull
//! other people's and merge them object by object. gitoxide cannot push yet, so the network
//! steps and the merge run the `git` program, which also brings the SSH agent and the git
//! credential helper (tokens) with it. It never asks for a password: a missing login is an error
//! that says how to set one up.

use super::{DEFAULT_EMAIL, DEFAULT_NAME, FileChange, Repo, Result, changes, driver_command, merge, msg, open};
use std::process::Command;

/// The remote every project uses.
pub const REMOTE: &str = "origin";

#[derive(Debug, Clone, serde::Serialize)]
pub struct Pushed {
    pub remote: String,
    pub branch: String,
    /// Revisions the remote did not have.
    pub revisions: usize,
    /// Files changed since the last revision: they stay local until committed.
    pub uncommitted: usize,
}

/// The objects one file could not merge.
#[derive(Debug, Clone, serde::Serialize)]
pub struct FileConflict {
    pub path: String,
    /// "component 12 (R1) was changed differently on both sides"; for other files, one line
    /// saying the text conflicts.
    pub objects: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Pulled {
    pub remote: String,
    pub branch: String,
    /// The pull changed nothing here: the remote had nothing new.
    pub up_to_date: bool,
    /// Only their revisions were new, so no merge revision was needed.
    pub fast_forward: bool,
    /// Revisions that came in.
    pub revisions: usize,
    /// Files the pull changed in the work tree.
    pub files: Vec<FileChange>,
    /// Empty when the merge went through. Otherwise nothing changed and these are why.
    pub conflicts: Vec<FileConflict>,
}

/// `text` with no sign-in, key or query in the addresses it names, for showing.
pub fn redact(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        let word = &after[..after.find(|c: char| c.is_whitespace() || "'\"`<>".contains(c)).unwrap_or(after.len())];
        let host = &word[..word.find('/').unwrap_or(word.len())];
        // A password with a `/` in it makes what is before it look like the host.
        let port = host.split_once(':').is_none_or(|(_, p)| p.bytes().all(|c| c.is_ascii_digit()));
        let sign_in = if host.contains('@') { host.rfind('@') } else if port { None } else { word.rfind('@') };
        let shown = &word[sign_in.map_or(0, |i| i + 1)..];
        let end = shown.find(['?', '#']).unwrap_or(shown.len());
        (out, rest) = (out + before + &shown[..end], &after[word.len()..]);
    }
    out + rest
}

/// Where the sign-in of an address ends, in what follows its `://`: 0 when it has none. A password
/// can hold a `/`, so an `@` after one counts too, unless it starts a folder as in `/@scope`.
fn sign_in_end(rest: &str) -> usize {
    let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    host.rfind('@').or_else(|| rest.match_indices('@').map(|(i, _)| i).rfind(|&i| !rest[..i].ends_with('/'))).map_or(0, |i| i + 1)
}

/// One address as it may be shown: what it is made of, without its sign-in and query. For text
/// that only may have an address in it there is [`redact`].
pub fn shown(address: &str) -> String {
    let Some((scheme, rest)) = address.split_once("://").filter(|(s, _)| !s.eq_ignore_ascii_case("file")) else { return address.to_string() };
    let open = &rest[sign_in_end(rest)..];
    format!("{scheme}://{}", &open[..open.find(['?', '#', ';']).unwrap_or(open.len())])
}

/// `%2F` as `/`, for a secret that git prints decoded.
fn decoded(text: &str) -> String {
    let (mut out, mut rest) = (vec![], text.as_bytes());
    while let Some((&c, after)) = rest.split_first() {
        let byte = after.get(..2).filter(|_| c == b'%').and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(byte.unwrap_or(c));
        rest = if byte.is_some() { &after[2..] } else { after };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `text` that a program wrote about `address`, without the secrets of that address.
pub fn hide(text: &str, address: &str) -> String {
    let Some((_, rest)) = address.split_once("://").filter(|(s, _)| !s.eq_ignore_ascii_case("file")) else { return text.to_string() };
    let (sign_in, open) = rest.split_at(sign_in_end(rest));
    let tail = &open[open.find(['?', '#', ';']).unwrap_or(open.len())..];
    let mut out = text.replace(address, &shown(address));
    if !sign_in.is_empty() { out = out.replace(sign_in, "") }
    if tail.len() > 1 { out = out.replace(tail, "") }
    let user = sign_in.trim_end_matches('@');
    let pass = user.split_once(':').map_or(user, |(_, p)| p);
    // A short one would be found in ordinary words.
    let mut secrets: Vec<String> = std::iter::once(pass).chain(tail.split(['?', '#', ';', '&']).map(|v| v.split_once('=').map_or(v, |(_, v)| v))).flat_map(|s| [s.to_string(), decoded(s)]).filter(|s| s.len() > 3).collect();
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for s in secrets { out = out.replace(&s, "***") }
    out
}

/// Explain a failed `git` run in plain words.
fn explain(what: &str, stderr: &str) -> String {
    let e = stderr.to_lowercase();
    let fix = if e.contains("would be overwritten") {
        "there are uncommitted changes elsewhere in the repository that this would overwrite: commit or stash them with git, then try again"
    } else if e.contains("permission denied (publickey") || e.contains("host key verification failed") {
        "the server refused the SSH key: add your key to the agent (`ssh-add`) and to your account on the server, or use an https address with a token"
    } else if e.contains("could not read username") || e.contains("terminal prompts disabled") || e.contains("authentication failed") || e.contains("could not read password") {
        "the server wants a login: store a token with git's credential helper (for example `git config --global credential.helper osxkeychain`, then push once from a terminal), or use an SSH address"
    } else if e.contains("could not resolve host") || e.contains("connection refused") || e.contains("timed out") {
        "the server could not be reached: check the address and the network"
    } else if e.contains("does not appear to be a git repository") || e.contains("not found") || e.contains("no such file") {
        "there is no repository at the remote address: check it, or create an empty repository there first"
    } else if e.contains("non-fast-forward") || e.contains("fetch first") || e.contains("rejected") {
        "the remote has revisions you do not have: pull first, then push"
    } else {
        "see the message above"
    };
    format!("{what} failed: {}. {fix}", redact(stderr.trim().lines().last().unwrap_or("no message")))
}

impl Repo {
    /// `git` in this work tree, never prompting. Ok(stdout) or the explained error.
    fn git(&self, what: &str, args: &[&str]) -> Result<String> {
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_SSH_COMMAND", std::env::var("GIT_SSH_COMMAND").unwrap_or_else(|_| "ssh -o BatchMode=yes".into()))
            .output()
            .map_err(|e| msg(format!("{what} needs the git program, which could not be run ({e}); install git and try again")))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            let said = String::from_utf8_lossy(&out.stderr).into_owned();
            let remote = self.remote_url();
            Err(msg(explain(what, &args.iter().copied().chain(remote.as_deref()).fold(said, |s, a| hide(&s, a)))))
        }
    }

    /// The remote's address, if one is set.
    pub fn remote_url(&self) -> Option<String> {
        self.repo.config_snapshot().string(format!("remote.{REMOTE}.url").as_str()).map(|u| u.to_string()).filter(|u| !u.is_empty())
    }

    /// Set (or with an empty `url`, remove) the remote: an SSH or https address, or a folder.
    pub fn set_remote(&self, url: &str) -> Result<Option<String>> {
        let url = url.trim();
        match (self.remote_url(), url.is_empty()) {
            (None, true) => {}
            (Some(_), true) => {
                self.git("removing the remote", &["remote", "remove", REMOTE])?;
            }
            (Some(_), false) => {
                self.git("setting the remote", &["remote", "set-url", REMOTE, url])?;
            }
            (None, false) => {
                self.git("setting the remote", &["remote", "add", REMOTE, url])?;
            }
        }
        Ok(open(&self.root)?.remote_url())
    }

    fn need_remote(&self) -> Result<(String, String)> {
        let url = self.remote_url().ok_or_else(|| msg("no remote is set; give its address with vcs.remote.set (History > Remote)"))?;
        let branch = self.branch().ok_or_else(|| msg("HEAD is not on a branch; check out a branch first"))?;
        Ok((url, branch))
    }

    fn count(&self, range: &str) -> usize {
        self.git("counting revisions", &["rev-list", "--count", range]).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
    }

    /// Send this branch's revisions to the remote. Uncommitted changes stay here (counted).
    pub fn push(&self) -> Result<Pushed> {
        let (_, branch) = self.need_remote()?;
        if self.head().is_none() {
            return Err(msg("there are no revisions to push yet; commit first (vcs.commit)"));
        }
        let tracking = format!("refs/remotes/{REMOTE}/{branch}");
        let known = self.git("reading the remote branch", &["rev-parse", "--verify", "--quiet", &tracking]).is_ok();
        let revisions = if known { self.count(&format!("{tracking}..HEAD")) } else { self.count("HEAD") };
        self.git("push", &["push", "--porcelain", "-u", REMOTE, &format!("HEAD:refs/heads/{branch}")])?;
        Ok(Pushed { remote: REMOTE.into(), branch, revisions, uncommitted: self.status()?.len() })
    }

    /// Fetch the remote's revisions of this branch and merge them, Coppercraft files object by
    /// object. Refused with uncommitted changes. On a conflict nothing changes and the result
    /// lists each object; `prefer` ("ours" or "theirs") settles every conflict that way instead.
    pub fn pull(&self, prefer: Option<&str>) -> Result<Pulled> {
        let (_, branch) = self.need_remote()?;
        if let Some(p) = prefer
            && p != "ours"
            && p != "theirs"
        {
            return Err(msg(format!("prefer is \"ours\" or \"theirs\", not \"{p}\"")));
        }
        let pending = self.status()?;
        if !pending.is_empty() {
            return Err(msg(format!("{} file(s) changed since the last revision ({}); commit them (vcs.commit) or discard them (vcs.discard) before pulling", pending.len(), pending.iter().map(|c| c.path.as_str()).collect::<Vec<_>>().join(", "))));
        }
        // A failed merge is undone below, which must never undo one someone else left open.
        if self.repo.git_dir().join("MERGE_HEAD").exists() {
            return Err(msg("a git merge is already in progress in this repository; finish it (`git commit`) or drop it (`git merge --abort`) before pulling"));
        }
        self.install_driver_here()?;
        self.git("pull (fetch)", &["fetch", REMOTE])?;
        let theirs = format!("refs/remotes/{REMOTE}/{branch}");
        let up_to_date = |fast_forward| Pulled { remote: REMOTE.into(), branch: branch.clone(), up_to_date: true, fast_forward, revisions: 0, files: vec![], conflicts: vec![] };
        if self.git("reading the remote branch", &["rev-parse", "--verify", "--quiet", &theirs]).is_err() {
            return Ok(up_to_date(false));
        }
        let before = self.head();
        let revisions = if before.is_some() { self.count(&format!("HEAD..{theirs}")) } else { self.count(&theirs) };
        if revisions == 0 {
            return Ok(up_to_date(false));
        }
        let driver = format!("merge.coppercraft.driver={}", driver_command());
        let mut args = vec!["-c", "merge.coppercraft.name=CopperCraft object merge", "-c", &driver];
        let config = self.repo.config_snapshot();
        let (name, email) = (format!("user.name={DEFAULT_NAME}"), format!("user.email={DEFAULT_EMAIL}"));
        if config.string("user.name").is_none() {
            args.extend(["-c", &name]);
        }
        if config.string("user.email").is_none() {
            args.extend(["-c", &email]);
        }
        let x = prefer.map(|p| format!("-X{p}"));
        let message = format!("Merge {REMOTE}/{branch}");
        args.extend(["merge", "--no-edit", "-m", &message]);
        if let Some(x) = &x {
            args.push(x);
        }
        args.push(&theirs);
        let mut cmd = Command::new("git");
        cmd.args(&args).current_dir(&self.root).env("GIT_TERMINAL_PROMPT", "0");
        if let Some(p) = prefer {
            cmd.env("COPPERCRAFT_MERGE_PREFER", p);
        }
        let out = cmd.output().map_err(|e| msg(format!("pull needs the git program, which could not be run ({e}); install git and try again")))?;
        if !out.status.success() {
            let conflicts = self.conflicts()?;
            let _ = self.git("undoing the merge", &["merge", "--abort"]);
            if conflicts.is_empty() {
                return Err(msg(explain("pull (merge)", &format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))));
            }
            return Ok(Pulled { remote: REMOTE.into(), branch, up_to_date: false, fast_forward: false, revisions, files: vec![], conflicts });
        }
        let after = open(&self.root)?;
        let head = after.head();
        let files = changes(&after.commit_files(before)?, &after.commit_files(head)?);
        let fast_forward = head == after.git("reading the remote branch", &["rev-parse", &theirs]).ok().and_then(|s| s.trim().parse().ok());
        Ok(Pulled { remote: REMOTE.into(), branch, up_to_date: false, fast_forward, revisions, files, conflicts: vec![] })
    }

    /// During a stopped merge: each unmerged file, with the objects that conflict.
    fn conflicts(&self) -> Result<Vec<FileConflict>> {
        let list = self.git("listing conflicts", &["diff", "--name-only", "--diff-filter=U"])?;
        let mut out = vec![];
        for path in list.lines().filter(|l| !l.is_empty()) {
            let stage = |n: u8| self.git("reading a conflict", &["show", &format!(":{n}:{path}")]).unwrap_or_default();
            let objects = if [".ccprj", ".ccsch", ".ccpcb", ".cceco", ".cclib"].iter().any(|e| path.ends_with(e)) {
                merge::merge(&stage(1), &stage(2), &stage(3)).conflicts
            } else {
                vec![]
            };
            let objects = if objects.is_empty() { vec!["the text was changed differently on both sides".to_string()] } else { objects };
            out.push(FileConflict { path: path.to_string(), objects });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{hide, redact, shown};

    const HARD: &[(&str, &str)] = &[
        ("https://sam:p'w9x@h.example/a.git", "p'w9x"), ("https://sam:p\"w9x@h.example/a.git", "p\"w9x"), ("https://sam:p<w9x@h.example/a.git", "p<w9x"), ("https://sam:p w9x@h.example/a.git", "p w9x"), ("https://sam:12/w9x@h.example/a.git", "12/w9x"),
        ("https://tok/w9x@h.example/a.git", "tok/w9x"), ("https://h.example/a.git;token=w9x9", "w9x9"), ("https://h.example/a.git?k=w9x9&b=2", "w9x9"), ("https://sam:p%2Fw9x@h.example/a.git", "p/w9x"), ("https://w9x9TOKEN@h.example/a.git", "w9x9TOKEN"),
    ];

    #[test]
    fn a_known_address_is_shown_from_its_parts() {
        for (address, _) in HARD {
            assert_eq!(shown(address), "https://h.example/a.git", "{address}");
        }
        for same in ["https://h.example:8443/@scope/a", "git@h.example:team/a.git", "/srv/a@b.git", "file:///srv/a@b.git", "C:\\parts\\a.git"] {
            assert_eq!(shown(same), same);
        }
    }

    #[test]
    fn what_git_says_of_an_address_has_none_of_its_secrets() {
        for (address, secret) in HARD {
            for said in [format!("fatal: unable to access '{address}/': no"), format!("fatal: bad password {secret} for sam")] {
                let out = redact(&hide(&said, address));
                assert!(!out.contains("w9x") && out.starts_with("fatal: "), "{address}: {out}");
            }
        }
        assert_eq!(hide("push to git failed", "ssh://git@h.example/a"), "push to git failed");
        assert_eq!(hide("no address", "https://h.example/a"), "no address");
    }

    #[test]
    fn a_file_address_is_left_alone() {
        let address = "file:///srv/me@host/a.git";
        let said = format!("fatal: repository '{address}' not found");
        assert_eq!(hide(&said, address), said);
        assert_eq!(shown(address), address);
    }

    #[test]
    fn an_address_is_shown_without_its_sign_in_and_query() {
        for (text, want) in [
            ("https://sam:pw@example.com/a.git", "https://example.com/a.git"), ("https://TOKEN@example.com/a.git", "https://example.com/a.git"), ("https://sam:p@w@example.com/a", "https://example.com/a"), ("https://sam:p/w@example.com/a", "https://example.com/a"),
            ("fatal: unable to access 'https://sam:pw@h.example/a.git?token=T/': no", "fatal: unable to access 'https://h.example/a.git': no"), ("https://h.example:8443/@scope/a", "https://h.example:8443/@scope/a"),
            ("https://a:b@x.example/1 and https://c:d@y.example/2", "https://x.example/1 and https://y.example/2"), ("git@example.com:team/a.git", "git@example.com:team/a.git"), ("no address", "no address"),
        ] {
            assert_eq!(redact(text), want);
        }
    }
}
