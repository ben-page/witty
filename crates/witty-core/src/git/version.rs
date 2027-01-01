//! Which Git this is, and which one Witty needs.

use std::fmt;

/// A version of Git, without its patch number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    /// The first number.
    pub major: u32,
    /// The second number.
    pub minor: u32,
}

impl Version {
    /// The oldest Git with every option Witty passes. 2.45 added `--no-lazy-fetch`: without it, reading a partial clone
    /// can start a network fetch.
    pub const REQUIRED: Self = Self {
        major: 2,
        minor: 45,
    };

    /// The version in what `git version` prints, such as `git version 2.43.0` or `git version 2.50.1 (Apple Git-155)`.
    #[must_use]
    pub fn parse(printed: &str) -> Option<Self> {
        let mut numbers = printed
            .trim_end()
            .strip_prefix("git version ")?
            .split(['.', ' ']);
        Some(Self {
            major: numbers.next()?.parse().ok()?,
            minor: numbers.next()?.parse().ok()?,
        })
    }

    /// What to tell the user if this is the Git found, and it is older than [`REQUIRED`](Self::REQUIRED).
    #[must_use]
    pub fn too_old(self) -> String {
        format!(
            "Git tabs need Git {} or newer, and the server found Git {self}.",
            Self::REQUIRED
        )
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_git_prints_gives_its_version() {
        let v = |major, minor| Some(Version { major, minor });
        for (printed, version) in [
            ("git version 2.43.0\n", v(2, 43)),
            ("git version 2.50.1 (Apple Git-155)\n", v(2, 50)),
            ("git version 2.45\n", v(2, 45)),
            ("git version 2.46.0-rc1\n", v(2, 46)),
            ("git version next\n", None),
            ("2.43.0\n", None),
            ("", None),
        ] {
            assert_eq!(Version::parse(printed), version, "{printed:?}");
        }
    }

    #[test]
    fn a_later_minor_version_is_newer() {
        let of = |major, minor| Version { major, minor };
        assert!(of(2, 9) < Version::REQUIRED);
        assert!(of(2, 44) < Version::REQUIRED);
        assert!(of(2, 45) >= Version::REQUIRED);
        assert!(of(3, 0) >= Version::REQUIRED);
    }

    #[test]
    fn the_message_names_both_versions() {
        let found = Version {
            major: 2,
            minor: 43,
        };
        assert_eq!(
            found.too_old(),
            "Git tabs need Git 2.45 or newer, and the server found Git 2.43."
        );
    }
}
