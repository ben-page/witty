//! The desktop activation token: the right to raise a window, handed from one process to another (Wayland's
//! `XDG_ACTIVATION_TOKEN`, X11's `DESKTOP_STARTUP_ID`; ADR-0021). Only a token that meets the rule can be built, so
//! one that breaks it never reaches a child's environment or the compositor.

/// The longest activation token, in bytes, that this crate passes on or accepts: the wire protocol's cap
/// (`jetty_protocol::MAX_ACTIVATION_TOKEN`, checked by `jetty_protocol::valid_activation_token`). jetty-platform
/// does not depend on jetty-protocol (standards §1.2), so the rule is repeated here; a jetty-ui test pins the two
/// together (a `jetty-tray` test does the same for the copy in jetty-dbus).
pub const MAX_ACTIVATION_TOKEN: usize = 256;

/// A desktop activation token that meets the rule: 1 to [`MAX_ACTIVATION_TOKEN`] bytes, each printable, non-space
/// ASCII (`0x21..=0x7e`). The protocol allows an absent token, never an empty one we would send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivationToken(String);

impl ActivationToken {
    /// `token`, if it meets the rule; `None` when it is empty, longer than [`MAX_ACTIVATION_TOKEN`] bytes or holds
    /// a byte outside printable, non-space ASCII.
    #[must_use]
    pub fn new(token: &str) -> Option<Self> {
        valid(token).then(|| Self(token.to_owned()))
    }

    /// The token's text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Whether `token` meets the activation token rule ([`ActivationToken`]); for checks that keep their own `String`.
pub(crate) fn valid(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_ACTIVATION_TOKEN
        && token.bytes().all(|b| b.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_valid_token_can_be_built() {
        let longest = "a".repeat(256);
        for good in ["x", "kwin-12345_abc.DEF~!", longest.as_str()] {
            let token = ActivationToken::new(good);
            assert_eq!(
                token.as_ref().map(ActivationToken::as_str),
                Some(good),
                "{good:?} is a valid token"
            );
        }
        let too_long = "a".repeat(257);
        for bad in [
            "",
            " ",
            "has space",
            "tab\there",
            "new\nline",
            "nul\0",
            "\u{7f}",
            "caf\u{e9}",
            too_long.as_str(),
        ] {
            assert_eq!(ActivationToken::new(bad), None, "{bad:?} is refused");
        }
        assert_eq!(MAX_ACTIVATION_TOKEN, 256);
    }
}
