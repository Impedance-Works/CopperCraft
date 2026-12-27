//! Sending a report: build the JSON the relay takes, POST it with the system curl, and read only
//! the HTTP status it wrote.

use super::{Fields, Kind};
use std::io::Write;
use std::process::{Command, Stdio};

/// Limits the relay checks.
const TITLE_MAX: usize = 200;
const BODY_MAX: usize = 10_000;
const APP_MAX: usize = 60;

/// What came of a send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Sent,
    TooMany,
    Failed,
}

impl Outcome {
    /// What the window says about this outcome.
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Sent => "Thank you. Your report was sent.",
            Self::TooMany => "Too many reports for now. Copy it and try again later.",
            Self::Failed => "The report could not be sent. Copy it and try again later.",
        }
    }
}

/// Whether the fields fit the relay's limits and there is a title to send.
pub(super) fn sendable(kind: Kind, fields: &Fields) -> bool {
    !fields.title.trim().is_empty() && too_long(kind, fields).is_none()
}

/// The first field over its limit, as the footer says it.
pub(super) fn too_long(kind: Kind, fields: &Fields) -> Option<String> {
    let labels = kind.labels();
    if fields.title.trim().chars().count() > TITLE_MAX {
        return Some(format!("{} is too long ({TITLE_MAX} characters at most).", labels[0]));
    }
    if fields.first.chars().count() > BODY_MAX {
        return Some(format!("{} is too long (10,000 characters at most).", labels[1]));
    }
    if fields.second.chars().count() > BODY_MAX {
        return Some(format!("{} is too long (10,000 characters at most).", labels[2]));
    }
    None
}

/// The app text with anything the relay does not take as a space, at most 60 characters.
pub(super) fn clean_app(version: &str) -> String {
    version.chars().map(|c| if c.is_ascii_alphanumeric() || " .+-()[]{}".contains(c) { c } else { ' ' }).take(APP_MAX).collect()
}

/// The report as the JSON the relay takes.
pub(super) fn body(kind: Kind, fields: &Fields, version: &str, system: &str) -> String {
    serde_json::json!({
        "kind": kind.name(),
        "title": fields.title.trim(),
        "first": fields.first.trim(),
        "second": fields.second.trim(),
        "app": clean_app(version),
        "system": system,
    })
    .to_string()
}

/// Turn curl's exit status and output into an outcome. The HTTP status is on the last line.
pub(super) fn outcome(exit: Option<i32>, output: &str) -> Outcome {
    if exit != Some(0) {
        return Outcome::Failed;
    }
    match output.rsplit('\n').next().unwrap_or_default().trim() {
        "201" => Outcome::Sent,
        "429" => Outcome::TooMany,
        _ => Outcome::Failed,
    }
}

/// POST `body` to `<address>/report` with the system curl. Runs on the caller's thread.
pub(super) fn post(address: &str, body: &str) -> Outcome {
    let url = format!("{}/report", address.trim_end_matches('/'));
    let mut cmd = Command::new("curl");
    cmd.args([
        "--disable",
        "--silent",
        "--show-error",
        "--proto",
        "=https",
        "--max-time",
        "20",
        "--request",
        "POST",
        "--header",
        "content-type: application/json",
        "--data-binary",
        "@-",
        "--output",
        "-",
        "--write-out",
        "\n%{http_code}",
        url.as_str(),
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, coppercraft_agent::find::NO_WINDOW);
    let Ok(mut child) = cmd.spawn() else { return Outcome::Failed };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(body.as_bytes());
    }
    match child.wait_with_output() {
        Ok(out) => outcome(out.status.code(), &String::from_utf8_lossy(&out.stdout)),
        Err(_) => Outcome::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn fields(title: &str) -> Fields {
        Fields { title: title.into(), first: "It closed.".into(), second: "It stayed open.".into() }
    }

    #[test]
    fn the_body_has_exactly_the_six_fields() {
        let text = body(Kind::Bug, &fields("Crash"), "1.0 [x]", "macOS");
        let v: Value = serde_json::from_str(&text).unwrap();
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["app", "first", "kind", "second", "system", "title"]);
        assert_eq!(v["kind"], "bug");
        assert_eq!(v["title"], "Crash");
        assert_eq!(v["first"], "It closed.");
        assert_eq!(v["second"], "It stayed open.");
        assert_eq!(v["app"], "1.0 [x]");
        assert_eq!(v["system"], "macOS");
        let feature: Value = serde_json::from_str(&body(Kind::Feature, &fields("Dark"), "1.0", "Linux")).unwrap();
        assert_eq!(feature["kind"], "feature");
    }

    #[test]
    fn odd_characters_in_the_version_become_spaces_and_it_is_cut() {
        assert_eq!(clean_app("1.2.3 (beta) +a/b_c;d"), "1.2.3 (beta) +a b c d");
        assert_eq!(clean_app(&format!("ab{}", "β".repeat(5))), "ab     ");
        assert_eq!(clean_app(&"x".repeat(80)).chars().count(), 60);
    }

    #[test]
    fn the_http_status_decides_the_outcome() {
        assert_eq!(outcome(Some(0), "{\"ok\":true}\n201"), Outcome::Sent);
        assert_eq!(outcome(Some(0), "{\"error\":\"too many\"}\n429"), Outcome::TooMany);
        assert_eq!(outcome(Some(0), "{\"error\":\"failed\"}\n502"), Outcome::Failed);
        assert_eq!(outcome(Some(0), ""), Outcome::Failed);
        assert_eq!(outcome(Some(0), "201"), Outcome::Sent);
        assert_eq!(outcome(Some(7), "\n201"), Outcome::Failed);
        assert_eq!(outcome(None, ""), Outcome::Failed);
        assert_eq!(Outcome::Sent.message(), "Thank you. Your report was sent.");
        assert_eq!(Outcome::TooMany.message(), "Too many reports for now. Copy it and try again later.");
        assert_eq!(Outcome::Failed.message(), "The report could not be sent. Copy it and try again later.");
    }

    #[test]
    fn a_title_of_201_characters_cannot_be_sent() {
        let long = fields(&"x".repeat(201));
        assert!(!sendable(Kind::Bug, &long));
        assert_eq!(too_long(Kind::Bug, &long).as_deref(), Some("Title is too long (200 characters at most)."));
        assert!(sendable(Kind::Bug, &fields(&format!("  {}  ", "x".repeat(200)))));
        assert!(!sendable(Kind::Bug, &fields("   ")));
        let first = Fields { title: "Ok".into(), first: "x".repeat(10_001), second: String::new() };
        assert!(!sendable(Kind::Bug, &first));
        assert_eq!(too_long(Kind::Bug, &first).as_deref(), Some("What happened is too long (10,000 characters at most)."));
        let second = Fields { title: "Ok".into(), first: String::new(), second: "x".repeat(10_001) };
        assert_eq!(too_long(Kind::Feature, &second).as_deref(), Some("Why is too long (10,000 characters at most)."));
    }
}
