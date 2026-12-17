//! The launch token the server gave this helper: read from the environment at start, sent when it attaches.

use std::ffi::OsStr;

use witty_protocol::{LAUNCH_TOKEN_VAR, WireToken};

/// The token in `value` (the variable [`LAUNCH_TOKEN_VAR`]): `None` when it is unset, or set to something that is no
/// valid token (not UTF-8, empty, too long, or with whitespace or a control character), which is logged and dropped.
pub(crate) fn parse(value: Option<&OsStr>) -> Option<WireToken> {
    let value = value?;
    let Some(text) = value.to_str() else {
        tracing::warn!("{LAUNCH_TOKEN_VAR} is not UTF-8: ignored");
        return None;
    };
    WireToken::try_new(text)
        .inspect_err(
            |e| tracing::warn!(error = %e, "{LAUNCH_TOKEN_VAR} is no valid token: ignored"),
        )
        .ok()
}

/// The token for the environment the helper started in.
pub(crate) fn from_env() -> Option<WireToken> {
    parse(std::env::var_os(LAUNCH_TOKEN_VAR).as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_valid_value_is_the_token() {
        let token = parse(Some(OsStr::new("0123456789abcdef0123456789abcdef")));
        assert_eq!(
            token.as_ref().map(WireToken::as_str),
            Some("0123456789abcdef0123456789abcdef")
        );
    }

    #[test]
    fn unset_is_none() {
        assert_eq!(parse(None), None);
    }

    #[test]
    fn a_value_no_token_can_be_is_dropped() {
        for bad in ["", "has space", "new\nline", &"x".repeat(5000)] {
            assert_eq!(parse(Some(OsStr::new(bad))), None, "{bad:?}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            assert_eq!(parse(Some(OsStr::from_bytes(&[0xff, 0xfe]))), None);
        }
    }
}
