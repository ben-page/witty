//! The desktop activation token: the right to raise a window, handed from one process to another (Wayland's
//! `XDG_ACTIVATION_TOKEN`, X11's `DESKTOP_STARTUP_ID`; ADR-0021). Only a token that meets the rule can be built, so
//! one that breaks it never reaches a child's environment or the compositor.

pub use witty_core::MAX_ACTIVATION_TOKEN;

/// A desktop activation token that meets the rule: 1 to [`MAX_ACTIVATION_TOKEN`] bytes of UTF-8 with no
/// whitespace, control or format character (`witty_core::valid_activation_token`, the rule every hop shares). The
/// protocol allows an absent token, never an empty one we would send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivationToken(String);

impl ActivationToken {
    /// `token`, if it meets the rule; `None` when it is empty, longer than [`MAX_ACTIVATION_TOKEN`] bytes or holds
    /// whitespace, a control or a format character.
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

/// Whether `token` meets the activation token rule ([`ActivationToken`]).
fn valid(token: &str) -> bool {
    witty_core::valid_activation_token(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_valid_token_can_be_built() {
        let longest = "a".repeat(256);
        let multibyte = "\u{e9}".repeat(128);
        for good in [
            "x",
            "kwin-12345_abc.DEF~!",
            "h\u{f4}te-123_TIME4567",
            "\u{4e3b}\u{673a}-9_TIME1",
            "\u{1f980}host_TIME2",
            multibyte.as_str(),
            longest.as_str(),
        ] {
            let token = ActivationToken::new(good);
            assert_eq!(
                token.as_ref().map(ActivationToken::as_str),
                Some(good),
                "{good:?} is a valid token"
            );
        }
        let too_long = "a".repeat(257);
        let multibyte_over = "\u{e9}".repeat(128) + "a";
        for bad in [
            "",
            " ",
            "has space",
            "tab\there",
            "new\nline",
            "nul\0",
            "\u{7f}",
            "\u{85}",
            "\u{a0}",
            "\u{2028}",
            "\u{202e}",
            "a\u{200b}",
            too_long.as_str(),
            multibyte_over.as_str(),
        ] {
            assert_eq!(ActivationToken::new(bad), None, "{bad:?} is refused");
        }
        assert_eq!(MAX_ACTIVATION_TOKEN, 256);
    }
}
