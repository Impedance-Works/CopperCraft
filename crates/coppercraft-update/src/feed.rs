//! Reads the signed update feeds, as strictly as Sparkle does: nothing of a feed
//! counts before its signature is checked, and a package only counts with its own signature.

use ed25519_dalek::{Signature, VerifyingKey};
use quick_xml::events::{BytesStart, Event};

/// Where every package is, so that not even a signed feed can point elsewhere.
const PACKAGES: &str = downloads!("releases/download/");
const SIGNATURES: &str = "<!-- sparkle-signatures:\n";

/// A package a feed offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub build: [u32; 3],
    /// The name people know it by: the release number, or the beta's date.
    pub title: String,
    /// Its `sparkle:shortVersionString`, empty when the feed does not say.
    short: String,
    pub url: String,
    pub length: usize,
    signature: String,
}

impl Package {
    pub fn is_genuine(&self, data: &[u8], key: &str) -> bool {
        data.len() == self.length && signed(data, &self.signature, key)
    }

    /// Its build alone, "CopperCraft Beta 2026.12.24.3410" is 2026.12.24.3410, after "version+" when
    /// the feed says that the version is another.
    pub fn version(&self) -> String {
        let build = self.title.rsplit(' ').next().unwrap_or(&self.title);
        if self.short.is_empty() || self.short == build { build.into() } else { format!("{}+{build}", self.short) }
    }

    pub fn number(&self) -> String {
        let [a, b, c] = self.build;
        format!("{a}.{b}.{c}")
    }
}

/// The newest package for `os` in this feed that is newer than `ours`, or why the feed is refused.
pub fn newer(feed: &[u8], key: &str, os: &str, ours: &str) -> Result<Option<Package>, String> {
    let ours = number(ours).ok_or("this copy does not know its own build number")?;
    let feed = genuine(feed, key).ok_or("the list of updates is not signed by CopperCraft, so nothing was installed")?;
    let found = packages(feed, os).ok_or("the list of updates could not be read")?;
    Ok(found.into_iter().filter(|p| p.build > ours).max_by_key(|p| p.build))
}

/// The part of the feed its signature covers. The signature is a comment right after that part.
fn genuine<'a>(feed: &'a [u8], key: &str) -> Option<&'a str> {
    let feed = std::str::from_utf8(feed).ok()?;
    let at = feed.rfind(SIGNATURES)?;
    let (body, note) = feed.split_at(at);
    let field = |name: &str| note.lines().find_map(|l| l.strip_prefix(name)).map(str::trim);
    let whole = field("length: ")?.parse() == Ok(body.len());
    (whole && signed(body.as_bytes(), field("edSignature: ")?, key)).then_some(body)
}

fn signed(data: &[u8], signature: &str, key: &str) -> bool {
    let check = || {
        let key = VerifyingKey::from_bytes(&base64(key)?.try_into().ok()?).ok()?;
        let signature = Signature::from_bytes(&base64(signature)?.try_into().ok()?);
        key.verify_strict(data, &signature).ok()
    };
    check().is_some()
}

fn packages(feed: &str, os: &str) -> Option<Vec<Package>> {
    let mut xml = quick_xml::Reader::from_str(feed);
    let (mut found, mut inside, mut title, mut short, mut build) = (Vec::new(), String::new(), String::new(), String::new(), None);
    loop {
        match xml.read_event().ok()? {
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == "enclosure".as_bytes() => {
                if attribute(&e, "sparkle:os")? == os {
                    let url = attribute(&e, "url")?;
                    if !url.strip_prefix(PACKAGES)?.bytes().all(|b| b.is_ascii_alphanumeric() || b"/.-_".contains(&b)) || url.contains("..") {
                        return None;
                    }
                    let (length, signature) = (attribute(&e, "length")?.parse().ok()?, attribute(&e, "sparkle:edSignature")?);
                    found.push(Package { build: build?, title: title.clone(), short: short.clone(), url, length, signature });
                }
            }
            Event::Start(e) => {
                inside = std::str::from_utf8(e.name().as_ref()).ok()?.to_string();
                if inside == "item" {
                    (title, short, build) = (String::new(), String::new(), None);
                }
            }
            Event::Text(text) => match inside.as_str() {
                "title" => title = text.decode().ok()?.into_owned(),
                "sparkle:shortVersionString" => short = text.decode().ok()?.into_owned(),
                "sparkle:version" => build = number(&text.decode().ok()?),
                _ => {}
            },
            Event::End(_) => inside.clear(),
            Event::Eof => return Some(found),
            _ => {}
        }
    }
}

fn attribute(e: &BytesStart, name: &str) -> Option<String> {
    let value = e.attributes().flatten().find(|a| a.key.as_ref() == name.as_bytes())?.value;
    String::from_utf8(value.into_owned()).ok()
}

fn number(text: &str) -> Option<[u32; 3]> {
    let parts: Option<Vec<u32>> = text.split('.').map(|p| p.parse().ok()).collect();
    parts?.try_into().ok()
}

/// Keys and signatures in a feed: base64 with padding, on one line.
fn base64(text: &str) -> Option<Vec<u8>> {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digits = text.trim_end_matches('=');
    let mut out = Vec::new();
    for chunk in digits.as_bytes().chunks(4) {
        let bits = chunk.iter().try_fold(0u32, |n, d| Some(n << 6 | DIGITS.iter().position(|x| x == d)? as u32))? << (6 * (4 - chunk.len()));
        out.extend_from_slice(&bits.to_be_bytes()[1..chunk.len()]);
    }
    text.len().is_multiple_of(4).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written by our release script and signed by Sparkle's own tool, with a key that is only in this test.
    const FEED: &str = include_str!("../tests/feed.xml");
    const KEY: &str = "n0UFAezl7/YMNGvGCczgSxGoBO3LfFvligAzv0KmyGQ=";
    const OTHER: &str = "11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=";

    #[test]
    fn a_newer_build_is_offered_and_only_its_own_file_is_genuine() {
        let p = newer(FEED.as_bytes(), KEY, "windows", "1.33.70").unwrap().unwrap();
        assert_eq!((p.number().as_str(), p.title.as_str(), p.length), ("1.34.10", "CopperCraft 0.1.2", 13));
        assert_eq!(p.version(), "0.1.2");
        let beta = Package { title: "CopperCraft Beta 2026.12.24.3410".into(), ..p.clone() };
        assert_eq!(beta.version(), "0.1.2+2026.12.24.3410");
        assert_eq!(Package { short: String::new(), ..beta }.version(), "2026.12.24.3410");
        assert_eq!(p.url, format!("{PACKAGES}v0.1.2/CopperCraft-0.1.2-windows-x64-Setup.exe"));
        assert!(p.is_genuine(b"an installer\n", KEY));
        for (data, key) in [("an_installer\n", KEY), ("an installer", KEY), ("an installer\n\n", KEY), ("an installer\n", OTHER)] {
            assert!(!p.is_genuine(data.as_bytes(), key), "{data:?}");
        }
    }

    #[test]
    fn the_same_or_an_older_build_is_never_offered() {
        for ours in ["1.34.10", "1.34.11", "1.100.0", "2.0.0"] {
            assert_eq!(newer(FEED.as_bytes(), KEY, "windows", ours), Ok(None), "{ours}");
        }
        assert!(newer(FEED.as_bytes(), KEY, "windows", "0.1.2.3").is_err());
        assert_eq!(newer(FEED.as_bytes(), KEY, "freebsd", "1.0.0"), Ok(None));
    }

    #[test]
    fn a_changed_or_unsigned_feed_is_refused() {
        let body = FEED.split(SIGNATURES).next().unwrap();
        let note = &FEED[body.len()..];
        for changed in [
            FEED.replace("1.34.10", "1.99.10"),
            FEED.replace("v0.1.2/", "v0.1.1/"),
            FEED.replace("length: 2223", "length: 2222"),
            FEED.replacen("<item>", "<item> ", 1),
            body.to_string(),
            format!("{body}<!-- more -->{note}"),
            format!("{note}{body}"),
            String::new(),
        ] {
            assert_ne!(changed, FEED);
            assert!(newer(changed.as_bytes(), KEY, "windows", "1.0.0").is_err(), "{changed}");
        }
        assert!(newer(FEED.as_bytes(), OTHER, "windows", "1.0.0").is_err());
        assert!(newer(FEED.as_bytes(), "", "windows", "1.0.0").is_err());
        // Anything after the signature is not signed, so it is not read.
        let extra = format!("{FEED}<item><sparkle:version>9.9.9</sparkle:version></item>");
        assert_eq!(newer(extra.as_bytes(), KEY, "windows", "1.34.10"), Ok(None));
    }

    #[test]
    fn a_package_from_elsewhere_is_refused_even_in_a_signed_feed() {
        // Copies from before 0.2 took packages from the repository's own address, in this form.
        for url in ["https://git.example.com/public/coppercraft-downloads/releases/download/a.exe", "https://example.com/a.exe",
            &PACKAGES.replace("https:", "http:"), &format!("{PACKAGES}../../../../other/a.exe"), &format!("{PACKAGES}a.exe?x=1")] {
            let feed = format!(r#"<item><sparkle:version>1.2.3</sparkle:version><enclosure sparkle:os="windows" url="{url}" length="1" sparkle:edSignature="a"/></item>"#);
            assert_eq!(packages(&feed, "windows"), None, "{url}");
        }
    }
}
