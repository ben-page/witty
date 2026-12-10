//! The size limits, the cap error, and the checks both directions share.

/// Largest frame body accepted or written (64 MiB).
pub const MAX_FRAME: usize = 64 * 1024 * 1024;
/// Largest terminal dimension (columns or rows) a client may request.
pub const MAX_DIM: u16 = 1000;
/// Largest `Input` payload (1 MiB).
pub const MAX_INPUT: usize = 1024 * 1024;
/// Largest `Paste` text (10 MiB).
pub const MAX_PASTE: usize = 10 * 1024 * 1024;
/// Longest display name (tab title, profile, repo, branch), in characters.
pub const MAX_TITLE: usize = jetty_core::MAX_DISPLAY_NAME;
/// Most zero-width chars (combining marks) carried per cell; the server drops
/// the rest when it copies a row, and the renderer draws no more than this.
pub const MAX_ZEROWIDTH_PER_CELL: usize = 16;
/// Most nodes a tab's flat layout may carry.
pub const MAX_LAYOUT_NODES: usize = 2 * 1024;
/// Most arguments in a launch command.
pub const MAX_ARGS: usize = 256;
/// Longest launch argument, environment key or value, or path, in bytes.
pub const MAX_ARG: usize = 4096;
/// Most environment pairs in a launch.
pub const MAX_ENV: usize = 256;
/// Longest agent id, in bytes.
pub const MAX_AGENT_ID: usize = jetty_core::MAX_ADAPTER_ID;
/// Most workspaces a `Workspaces` list may carry.
pub const MAX_WORKSPACES: usize = 1024;
/// Longest command text carried in a closed session, in bytes.
pub const MAX_COMMAND: usize = jetty_core::MAX_COMMAND_LEN;
/// Longest terminal status message, in bytes.
pub const MAX_STATUS_MSG: usize = 2048;
/// Most activity entries in one `Activity` message.
pub const MAX_ACTIVITY_ENTRIES: usize = 1000;
/// Longest activity output in one `ActivityOutput` message, in bytes (1 MiB).
pub const MAX_ACTIVITY_OUTPUT: usize = 1_048_576;
/// Longest consent path or addition, in bytes.
pub const MAX_CONSENT_TEXT: usize = 16_384;
/// Longest notification title, in characters.
pub const MAX_NOTIFY_TITLE: usize = jetty_core::MAX_NOTIFY_TITLE;
/// Longest notification body, in characters.
pub const MAX_NOTIFY_BODY: usize = jetty_core::MAX_NOTIFY_BODY;
/// Longest desktop activation token, in bytes.
pub const MAX_ACTIVATION_TOKEN: usize = 256;
/// Most terminals (and, separately, tabs) in one `ServerMsg::Overview`.
pub const MAX_OVERVIEW_TERMINALS: usize = 4096;
/// Longest `DesktopServices` hint, in bytes. What bounds it: the tray's hint is at most two fixed sentences
/// joined by a space, and `services_check.rs` pins that pair under this cap.
pub const MAX_DESKTOP_HINT: usize = 2048;
/// Longest `KeyEvent::text`, in bytes.
pub const MAX_KEY_TEXT: usize = 64;
/// Longest `Span::word_chars`, in bytes.
pub const MAX_WORD_CHARS: usize = 256;
/// Longest `SearchQuery::pattern`, in bytes.
pub const MAX_SEARCH_PATTERN: usize = 4096;
/// Longest `SearchOutcome::BadPattern` message, in bytes.
pub const MAX_SEARCH_ERROR: usize = 1024;
/// Most matches in one `ServerMsg::SearchMatches`.
pub const MAX_VISIBLE_MATCHES: usize = 1024;
/// Longest string in a `ServerMsg::Link` target, in bytes: a longer URI is never linked (spec §2).
pub const MAX_LINK_BYTES: usize = jetty_core::MAX_URI_BYTES;
/// Most ranges in one `ServerMsg::Link`.
pub const MAX_LINK_RANGES: usize = 64;

/// A client message violated a cap.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CapError {
    /// A size or length exceeded its limit.
    #[error("{field} is {actual}, over the limit of {limit}")]
    TooLarge {
        /// The offending field.
        field: &'static str,
        /// The maximum allowed.
        limit: usize,
        /// The value received.
        actual: usize,
    },
    /// A dimension was 0 or above [`MAX_DIM`].
    #[error("{field} is {actual}, must be within 1..={limit}")]
    BadDimension {
        /// The offending field.
        field: &'static str,
        /// The maximum allowed.
        limit: u16,
        /// The value received.
        actual: u16,
    },
    /// A string held a character its field cannot carry (NUL, or an empty or
    /// `=`-containing environment key).
    #[error("{field} holds a character it cannot carry")]
    BadText {
        /// The offending field.
        field: &'static str,
    },
    /// A list did not hold the number of entries it must.
    #[error("{field} holds {actual}, expected {expected}")]
    CountMismatch {
        /// The offending field.
        field: &'static str,
        /// The count it must hold.
        expected: usize,
        /// The count received.
        actual: usize,
    },
    /// A float was NaN or infinite, or not positive where required.
    #[error("{field} is not an acceptable number")]
    BadNumber {
        /// The offending field.
        field: &'static str,
    },
}

pub(super) fn check_len(field: &'static str, actual: usize, limit: usize) -> Result<(), CapError> {
    if actual > limit {
        Err(CapError::TooLarge {
            field,
            limit,
            actual,
        })
    } else {
        Ok(())
    }
}

pub(super) fn check_dim(field: &'static str, actual: u16) -> Result<(), CapError> {
    if (1..=MAX_DIM).contains(&actual) {
        Ok(())
    } else {
        Err(CapError::BadDimension {
            field,
            limit: MAX_DIM,
            actual,
        })
    }
}

// The model cuts workspace names to `jetty_core::MAX_WORKSPACE_NAME`, so every name it holds passes `check_name`.
const _: () = assert!(jetty_core::MAX_WORKSPACE_NAME <= MAX_TITLE);

/// A display name: at most [`MAX_TITLE`] characters.
pub(super) fn check_name(field: &'static str, s: &str) -> Result<(), CapError> {
    check_len(field, s.chars().count(), MAX_TITLE)
}

/// A repo id or worktree path: at most [`MAX_ARG`] bytes.
pub(super) fn check_path(field: &'static str, s: &str) -> Result<(), CapError> {
    check_len(field, s.len(), MAX_ARG)
}

/// Whether `token` is a valid desktop activation token on the wire: at most [`MAX_ACTIVATION_TOKEN`] bytes of
/// printable, non-space ASCII (`0x21..=0x7e`). The one rule for every message that carries a token; clients use
/// it too before passing a token on.
pub fn valid_activation_token(token: &str) -> bool {
    token.len() <= MAX_ACTIVATION_TOKEN && token.bytes().all(|b| b.is_ascii_graphic())
}

/// An activation token: at most [`MAX_ACTIVATION_TOKEN`] bytes of printable, non-space ASCII.
pub(super) fn check_token(token: Option<&String>) -> Result<(), CapError> {
    let Some(token) = token else { return Ok(()) };
    check_len("activation token", token.len(), MAX_ACTIVATION_TOKEN)?;
    if valid_activation_token(token) {
        Ok(())
    } else {
        Err(CapError::BadText {
            field: "activation token",
        })
    }
}
