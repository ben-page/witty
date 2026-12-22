//! The size limits, the cap error, and the checks both directions share.

/// Largest frame body of a server-to-client message (64 MiB): the server writes none larger and a client reads none
/// larger once welcomed.
pub const MAX_SERVER_FRAME: usize = 64 * 1024 * 1024;
/// Largest frame body of a client-to-server message once the handshake is done (16 MiB): room for a `Paste` of
/// [`MAX_PASTE`]. A client writes none larger; the server drops a client that sends one.
pub const MAX_CLIENT_FRAME: usize = 16 * 1024 * 1024;
/// Largest frame body read during the handshake, in either direction (4 MiB): room for the largest valid `Attach`
/// (about 3 MiB, a launch with every list and text at its cap), so a peer cannot claim more before it said `Hello`.
pub const MAX_HANDSHAKE_FRAME: usize = 4 * 1024 * 1024;
/// Largest terminal dimension (columns or rows) a client may request.
pub const MAX_DIM: u16 = 1000;
/// Largest `Text` payload (1 MiB).
pub const MAX_INPUT: usize = 1024 * 1024;
/// Largest `Paste` text (10 MiB).
pub const MAX_PASTE: usize = 10 * 1024 * 1024;
/// Longest display name (tab title, profile, repo, branch), in characters.
pub const MAX_TITLE: usize = witty_core::MAX_DISPLAY_NAME;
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
pub const MAX_AGENT_ID: usize = witty_core::MAX_ADAPTER_ID;
/// Most workspaces a `Workspaces` list may carry.
pub const MAX_WORKSPACES: usize = 1024;
/// Longest command text carried in a closed session, in bytes.
pub const MAX_COMMAND: usize = witty_core::MAX_COMMAND_LEN;
/// Longest terminal status message, in bytes.
pub const MAX_STATUS_MSG: usize = 2048;
/// Most activity entries in one `Activity` message.
pub const MAX_ACTIVITY_ENTRIES: usize = 1000;
/// Longest activity output in one `ActivityOutput` message, in bytes (1 MiB).
pub const MAX_ACTIVITY_OUTPUT: usize = 1_048_576;
/// Longest consent path or addition, in bytes.
pub const MAX_CONSENT_TEXT: usize = 16_384;
/// Longest consent summary (the sentence saying what is added and why), in bytes. A sentence, not a document: far
/// under [`MAX_CONSENT_TEXT`], which has to hold a whole settings file path or addition. The server cuts a longer one.
pub const MAX_CONSENT_SUMMARY: usize = 1024;
/// Longest notification title, in characters.
pub const MAX_NOTIFY_TITLE: usize = witty_core::MAX_NOTIFY_TITLE;
/// Longest notification body, in characters.
pub const MAX_NOTIFY_BODY: usize = witty_core::MAX_NOTIFY_BODY;
/// Longest desktop activation token, in bytes.
pub const MAX_ACTIVATION_TOKEN: usize = witty_core::MAX_ACTIVATION_TOKEN;
/// Most terminals (and, separately, tabs) in one `ServerMsg::Overview`. The server stops its Overview here, in build
/// order (#123); a test pins that an Overview at this count, every text at its cap, fits [`MAX_SERVER_FRAME`].
pub const MAX_OVERVIEW_TERMINALS: usize = 1024;
/// Most terminals in one `ServerMsg::Workspace`: the most a workspace
/// holds (core invariant 7), so a view never cuts.
pub const MAX_WORKSPACE_TERMINALS: usize = witty_core::MAX_WORKSPACE_TERMINALS;
/// Room for the maximum number of single-terminal tabs and independent Git tabs.
pub const MAX_WORKSPACE_TABS: usize = MAX_WORKSPACE_TERMINALS + witty_core::MAX_GIT_TABS;
/// Longest `Hello.client_version`, `Welcome.server_version` and `Incompatible.server_version`, in bytes.
pub const MAX_VERSION: usize = 64;
/// Longest `Notice` text, in bytes: room for a sentence quoting a command of [`MAX_COMMAND`] bytes. The server cuts
/// a longer one on a character boundary.
pub const MAX_NOTICE: usize = 2 * MAX_COMMAND;
/// Longest `SelectedText`, in bytes: a frame's room, less 1 MiB for the message's own framing. The server answers a
/// longer selection with an empty text and a notice.
pub const MAX_SELECTED_TEXT: usize = MAX_SERVER_FRAME - 1024 * 1024;
/// Most sessions in one `ServerMsg::ClosedSessions`: the Recently closed list's length.
pub const MAX_CLOSED_SESSIONS: usize = witty_core::RECENTLY_CLOSED_CAP;
/// Longest agent session id, in bytes.
pub const MAX_AGENT_SESSION_ID: usize = witty_core::MAX_KEY_LEN;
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
pub const MAX_LINK_BYTES: usize = witty_core::MAX_URI_BYTES;
/// Most ranges in one `ServerMsg::Link`.
pub const MAX_LINK_RANGES: usize = 64;

/// A message, in either direction, or a capped value (`WireText`, `WireVec` and the like), violated a cap.
/// In `TooLarge`, `field` is the value's kind ("text", "list", "name", "path") when a capped type raised it, and
/// a field name when a validator did.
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
    /// A number was nonfinite, or not positive where required.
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

// The model cuts workspace names to `witty_core::MAX_WORKSPACE_NAME`, so every name it holds fits a `WireName`.
const _: () = assert!(witty_core::MAX_WORKSPACE_NAME <= MAX_TITLE);

/// Whether `token` is a valid desktop activation token on the wire: 1 to [`MAX_ACTIVATION_TOKEN`] bytes of UTF-8 with
/// no whitespace, control or format character (`witty_core::valid_activation_token`, the one rule), the rule
/// [`crate::WireToken`] enforces. Clients use it before passing a token on.
#[must_use]
pub fn valid_activation_token(token: &str) -> bool {
    crate::capped::token_fault(token).is_none()
}

/// Maximum decoded bytes in one approved OSC 52 write.
pub const MAX_CLIPBOARD_BYTES: usize = 1 << 20;
