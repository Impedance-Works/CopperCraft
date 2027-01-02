//! CopperCraft's package on Linux, through apt, which downloads, checks the signatures and installs.
//! Looking needs no rights: it fetches only CopperCraft's list, into the user's cache folder, and never
//! touches the system's lists. Installing is `packaging/linux/update`, run as root after the password.

use crate::{Channel, State};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The source the package writes, and the copy that `packaging/linux/postinst` writes it from.
const SOURCE: &str = "/etc/apt/sources.list.d/coppercraft.sources";
const SHIPPED: &str = "/usr/share/coppercraft/apt.sources";
const PKEXEC: &str = "/usr/bin/pkexec";
const HELPER: &str = "/usr/lib/coppercraft/update";
/// As on Windows.
const AGENT: &str = concat!("CopperCraft/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    /// The channel the source follows; None without a source.
    pub channel: Option<Channel>,
    pub state: State,
}

/// What came of [`install`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Installed,
    /// The password was not given.
    Cancelled,
    Failed(String),
}

/// Whether this copy came as a package that brings the source. Still so once the package has been
/// replaced under the running app, whose path then ends in " (deleted)".
pub fn packaged() -> bool {
    Path::new(SHIPPED).is_file() && std::env::current_exe().is_ok_and(|exe| exe.starts_with("/usr"))
}

pub fn followed() -> Option<Channel> {
    channel(&std::fs::read_to_string(SOURCE).ok()?)
}

/// Fetch CopperCraft's list and say what it offers.
pub fn look() -> Result<Known, String> {
    let channel = followed();
    // Without a source there is nothing to fetch; the app says that the source is missing.
    let state = if channel.is_none() { State::Current } else { check(&options(Path::new(SOURCE), &folder()?)?)? };
    Ok(Known { channel, state })
}

/// Whether [`install`] can run: the package brought its helper, and the system can ask for the password.
pub fn can_install() -> bool {
    Path::new(PKEXEC).is_file() && Path::new(HELPER).is_file()
}

/// Ask for the password and install the newest package. Takes as long as that takes.
pub fn install() -> Outcome {
    // Without the agent of its own, pkexec never asks in a terminal that nobody looks at.
    let run = Command::new(PKEXEC).args(["--disable-internal-agent", HELPER]).stdin(std::process::Stdio::null()).output();
    let out = match run {
        Ok(out) => out,
        Err(e) => return Outcome::Failed(format!("pkexec did not start: {e}")),
    };
    let done = outcome(out.status.code(), &String::from_utf8_lossy(&out.stderr));
    // apt also succeeds when it keeps a package back.
    let kept = || folder().and_then(|f| options(Path::new(SOURCE), &f)).and_then(|o| versions_now(&o)).is_ok_and(|(installed, candidate)| installed != candidate);
    if done == Outcome::Installed && kept() { Outcome::Failed("the system kept the old version".into()) } else { done }
}

/// By how the helper, or pkexec before it, ended.
fn outcome(code: Option<i32>, said: &str) -> Outcome {
    match code {
        Some(0) => Outcome::Installed,
        // pkexec's own: the window that asks was closed, and everything else that kept the helper from running.
        Some(126) => Outcome::Cancelled,
        Some(127) => Outcome::Failed("the password was not accepted, or could not be asked for".into()),
        _ => Outcome::Failed(plain(said, "apt could not install it")),
    }
}

/// What apt said, in plain words.
fn plain(said: &str, otherwise: &str) -> String {
    let any = |words: &[&str]| words.iter().any(|w| said.contains(w));
    if any(&["Could not get lock"]) {
        "another program is installing software, so try again when it has finished".into()
    } else if any(&["NO_PUBKEY", "GPG error", "is not signed", "signatures were invalid"]) {
        "the signature of the update was not accepted".into()
    } else if any(&["Could not resolve", "Could not connect", "Failed to fetch"]) {
        "no connection".into()
    } else if any(&["no CopperCraft software source"]) {
        "the CopperCraft software source is switched off or gone".into()
    } else {
        otherwise.into()
    }
}

/// The user's own folder for CopperCraft's list, closed to others.
fn folder() -> Result<PathBuf, String> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let cache = var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache"))).ok_or("there is no home folder")?;
    Ok(cache.join("coppercraft/apt"))
}

/// What makes apt read `source` alone and keep what it fetches in `folder`. What is installed is still
/// the system's own record.
fn options(source: &Path, folder: &Path) -> Result<Vec<String>, String> {
    let made = |folder: &Path| {
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.recursive(true).create(folder).map_err(|e| format!("could not make {}: {e}", folder.display()))
    };
    made(&folder.join("lists/partial"))?;
    made(&folder.join("cache/archives/partial"))?;
    let set = [
        format!("Dir::Etc::sourcelist={}", source.display()),
        "Dir::Etc::sourceparts=-".into(),
        format!("Dir::State::Lists={}", folder.join("lists").display()),
        format!("Dir::Cache={}", folder.join("cache").display()),
        // A list that could not be fetched is a failure, not a warning.
        "APT::Update::Error-Mode=any".into(),
        // Tells the app's own look, with CopperCraft open, from the system's updater in the download counts.
        format!("Acquire::http::User-Agent={AGENT}"),
        format!("Acquire::https::User-Agent={AGENT}"),
    ];
    Ok(set.into_iter().flat_map(|o| ["-o".to_string(), o]).collect())
}

fn check(options: &[String]) -> Result<State, String> {
    apt("apt-get", options, &["update"])?;
    let (installed, candidate) = versions_now(options)?;
    if candidate == installed {
        return Ok(State::Current);
    }
    // The package's number is for apt. People know a version by the name of its release.
    let shown = apt("apt-cache", options, &["show", &format!("coppercraft={candidate}")])?;
    Ok(State::Offered(release(&shown).unwrap_or(candidate)))
}

fn versions_now(options: &[String]) -> Result<(String, String), String> {
    versions(&apt("apt-cache", options, &["policy", "coppercraft"])?).ok_or("the system does not know the package coppercraft".into())
}

fn apt(program: &str, options: &[String], arguments: &[&str]) -> Result<String, String> {
    let out = Command::new(program).args(options).args(arguments).env("LC_ALL", "C").output().map_err(|e| format!("{program} did not start: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(plain(&String::from_utf8_lossy(&out.stderr), "apt could not read the CopperCraft software source"))
    }
}

/// The channel a source file follows, unless it is switched off.
fn channel(source: &str) -> Option<Channel> {
    let field = |name: &str| source.lines().find_map(|l| l.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case(name))).map(|(_, v)| v.trim());
    if field("Enabled").is_some_and(|v| v.eq_ignore_ascii_case("no")) {
        return None;
    }
    // Packages from before 0.2 wrote raw/branch/main/apt/<channel>/, and a changed source still says so.
    Channel::from_id(field("Suites")?.trim_end_matches('/').rsplit('/').next()?)
}

/// The installed version and the one apt would install, from `apt-cache policy`.
fn versions(policy: &str) -> Option<(String, String)> {
    let field = |name: &str| policy.lines().find_map(|l| l.trim().strip_prefix(name)).map(str::trim).filter(|v| *v != "(none)").map(str::to_string);
    Some((field("Installed:")?, field("Candidate:")?))
}

/// The build a package is, from where the repository's list says its file is, after "version+" when
/// the list says which version that is.
fn release(show: &str) -> Option<String> {
    let file = show.lines().find_map(|l| l.strip_prefix("Filename: "))?;
    let tag = file.split_once("releases/download/")?.1.split_once('/')?.0;
    let build = tag.trim_start_matches('v').trim_end_matches("-beta");
    let version = show.lines().find_map(|l| l.strip_prefix("Coppercraft-Version: ").or_else(|| l.strip_prefix("CopperCraft-Version: "))).map(str::trim);
    Some(version.filter(|v| *v != build).map_or_else(|| build.to_string(), |v| format!("{v}+{build}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_source_names_the_channel() {
        let source = "# For the other channel, write staging or main in the Suites line.\nTypes: deb\nSuites: staging/\n";
        assert_eq!(channel(source), Some(Channel::Staging));
        assert_eq!(channel(&source.replace("staging/", "main/")), Some(Channel::Main));
        assert_eq!(channel(&source.replace("staging/", "raw/branch/main/apt/staging/")), Some(Channel::Staging));
        assert_eq!(channel(&format!("{source}Enabled: no\n")), None);
        assert_eq!(channel("Suites: noble\n"), None);
    }

    #[test]
    fn apt_tells_what_is_installed_and_what_it_offers() {
        let policy = "coppercraft:\n  Installed: 1.33.80\n  Candidate: 1.34.10\n  Version table:\n     1.34.10 500\n";
        assert_eq!(versions(policy), Some(("1.33.80".into(), "1.34.10".into())));
        assert_eq!(versions("coppercraft:\n  Installed: (none)\n  Candidate: 1.34.10\n"), None);
        assert_eq!(release("Package: coppercraft\nFilename: releases/download/v2026.12.24.3410-beta/a.deb\n").as_deref(), Some("2026.12.24.3410"));
        assert_eq!(release("Filename: releases/download/v0.1.3/a.deb\n").as_deref(), Some("0.1.3"));
        let beta = "CopperCraft-Version: 0.3.0\nFilename: releases/download/v2026.12.31.625000-beta/a.deb\n";
        assert_eq!(release(beta).as_deref(), Some("0.3.0+2026.12.31.625000"));
        assert_eq!(release("Filename: pool/a.deb\n"), None);
    }

    #[test]
    fn how_an_install_ended_is_told_in_plain_words() {
        assert_eq!(outcome(Some(0), ""), Outcome::Installed);
        assert_eq!(outcome(Some(126), ""), Outcome::Cancelled);
        assert!(matches!(outcome(Some(127), ""), Outcome::Failed(why) if why.contains("password")));
        for (said, why) in [
            ("E: Could not get lock /var/lib/dpkg/lock-frontend", "another program"),
            ("W: Failed to fetch https://x/InRelease  Could not resolve 'x'", "no connection"),
            ("W: GPG error: https://x staging/ InRelease: NO_PUBKEY 1", "signature"),
            ("no CopperCraft software source", "switched off or gone"),
            ("E: Unable to correct problems", "apt could not install it"),
        ] {
            assert!(matches!(outcome(Some(1), said), Outcome::Failed(w) if w.contains(why)), "{said}");
        }
    }

    /// The real apt, as this user, on a repository in a folder and a made up record of what is installed.
    #[cfg(target_os = "linux")]
    #[test]
    fn apt_reads_only_the_source_it_is_given_without_rights() {
        if Command::new("apt-get").arg("--version").output().is_err() {
            eprintln!("no apt-get here: not tried");
            return;
        }
        let dir = std::env::temp_dir().join(format!("coppercraft-apt-{}", std::process::id()));
        let repository = dir.join("repository");
        std::fs::create_dir_all(&repository).unwrap();
        let write = |name: &str, text: String| std::fs::write(dir.join(name), text).unwrap();
        let package = "Package: coppercraft\nVersion: 2\nArchitecture: all\nFilename: releases/download/v9.9.9/a.deb\nSize: 1\nDescription: x\n";
        write("repository/Packages", package.into());
        let sum = Command::new("sha256sum").arg(repository.join("Packages")).output().unwrap();
        let sum = String::from_utf8(sum.stdout).unwrap();
        write("repository/Release", format!("Suite: test\nSHA256:\n {} {} Packages\n", sum.split(' ').next().unwrap(), package.len()));
        write("coppercraft.sources", format!("Types: deb\nURIs: file://{}/\nSuites: ./\nTrusted: yes\n", repository.display()));
        let found = |installed: &str| {
            write("status", format!("Package: coppercraft\nStatus: install ok installed\nArchitecture: all\nVersion: {installed}\nDescription: x\n"));
            let mut options = options(&dir.join("coppercraft.sources"), &dir.join("own")).unwrap();
            options.extend(["-o".into(), format!("Dir::State::status={}", dir.join("status").display())]);
            check(&options)
        };
        assert_eq!(found("1"), Ok(State::Offered("9.9.9".into())));
        assert_eq!(found("2"), Ok(State::Current));
        std::fs::remove_dir_all(&repository).unwrap();
        assert!(found("1").is_err(), "a list that cannot be fetched");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The downloads address counts the app's own look apart from the system's updater by this name.
    #[cfg(target_os = "linux")]
    #[test]
    fn apt_says_that_coppercraft_asks() {
        use std::io::{Read, Write};
        if Command::new("apt-get").arg("--version").output().is_err() {
            eprintln!("no apt-get here: not tried");
            return;
        }
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        let asked = std::thread::spawn(move || {
            let (mut connection, _) = server.accept().unwrap();
            let mut request = Vec::new();
            let mut part = [0; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let read = connection.read(&mut part).unwrap();
                assert!(read > 0);
                request.extend_from_slice(&part[..read]);
            }
            connection.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            String::from_utf8(request).unwrap()
        });
        let dir = std::env::temp_dir().join(format!("coppercraft-apt-agent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("coppercraft.sources");
        std::fs::write(&source, format!("Types: deb\nURIs: http://{address}/\nSuites: ./\nTrusted: yes\n")).unwrap();
        let mut options = options(&source, &dir.join("own")).unwrap();
        options.extend(["-o".into(), "Acquire::http::Proxy=DIRECT".into()]);
        assert!(check(&options).is_err());
        let request = asked.join().unwrap();
        // apt adds " non-interactive" when no one is at a terminal, and the Worker takes both.
        let said = request.lines().find_map(|l| l.strip_prefix("User-Agent: ")).unwrap_or_default();
        assert_eq!(said.strip_suffix(" non-interactive").unwrap_or(said), AGENT, "{request}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
