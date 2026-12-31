//! The version people see of this build, and the identity that tells one build from another.

use super::Channel;

/// The version in Cargo.toml.
pub const NUMBER: &str = env!("CARGO_PKG_VERSION");

/// The version with what kind of build this is: "0.3.0", "0.3.0 beta" or "0.3.0 development build".
pub fn label() -> &'static str {
    label_of(Channel::built())
}

fn label_of(built: Option<Channel>) -> &'static str {
    match built {
        Some(Channel::Main) => NUMBER,
        Some(Channel::Staging) => concat!(env!("CARGO_PKG_VERSION"), " beta"),
        None => concat!(env!("CARGO_PKG_VERSION"), " development build"),
    }
}

/// Which build this is, as packaging names it: the release number, a beta's `YYYY.MM.DD.N`, or the
/// version in Cargo.toml for a development build. Compare builds with this, and show [`label`].
pub fn identity() -> &'static str {
    option_env!("COPPERCRAFT_VERSION").unwrap_or(NUMBER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_says_what_kind_of_build_it_is() {
        assert_eq!(label_of(Some(Channel::Main)), NUMBER);
        assert_eq!(label_of(Some(Channel::Staging)), format!("{NUMBER} beta"));
        assert_eq!(label_of(None), format!("{NUMBER} development build"));
    }
}
