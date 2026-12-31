//! Size caps for peer-supplied data and the validation that enforces them.
//!
//! Every text and list field of a wire type, in both directions, is a capped type ([`crate::WireName`],
//! [`crate::WirePath`], [`crate::WireText`], [`crate::WireVec`], [`crate::WireToken`], [`crate::WireVersion`]): it
//! cannot hold more than its cap, and decoding refuses more before it allocates past it (the frame reader reports that
//! refusal apart from a malformed frame, [`crate::cap_refusal`]). What a client sends is refused over its cap, never
//! cut. [`validate_client_msg`] keeps the number, dimension and content rules no type carries.
//!
//! On the server-to-client side, the exceptions are counted against another field, and [`validate_server_msg`] checks
//! them:
//!
//! - `TermUpdate.changed`: at most `rows` rows, each `index` below `rows`;
//! - `TermUpdate.failed_rows`: at most `rows`, each below `rows` (`None` keeps the last set);
//! - `TermUpdate.row_starts`: exactly `rows` positions when present (`None` keeps the last set);
//! - a row's runs, their text and its zero-width marks (`EncodedRow`, `Run`): bounded by the frame and by the
//!   update's columns when the client decodes the row (`decode_row`); the row encoding is unchanged by the capped
//!   types.

mod client;
mod limits;
mod server;
#[cfg(test)]
mod tests;

pub use client::{valid_client_env_value, validate_client_msg};
pub use limits::{
    CapError, MAX_ACTIVATION_TOKEN, MAX_ACTIVITY_ENTRIES, MAX_ACTIVITY_OUTPUT, MAX_AGENT_ID,
    MAX_AGENT_SESSION_ID, MAX_ARG, MAX_ARGS, MAX_CLIENT_FRAME, MAX_CLIPBOARD_BYTES,
    MAX_CLOSED_SESSIONS, MAX_COMMAND, MAX_CONSENT_SUMMARY, MAX_CONSENT_TEXT, MAX_DESKTOP_HINT,
    MAX_DIM, MAX_ENV, MAX_HANDSHAKE_FRAME, MAX_INPUT, MAX_KEY_TEXT, MAX_LAYOUT_NODES,
    MAX_LINK_BYTES, MAX_LINK_RANGES, MAX_NOTICE, MAX_NOTIFY_BODY, MAX_NOTIFY_TITLE,
    MAX_OVERVIEW_TERMINALS, MAX_PASTE, MAX_SEARCH_ERROR, MAX_SEARCH_PATTERN, MAX_SELECTED_TEXT,
    MAX_SERVER_FRAME, MAX_STATUS_MSG, MAX_TITLE, MAX_VERSION, MAX_VISIBLE_MATCHES, MAX_WORD_CHARS,
    MAX_WORKSPACE_TABS, MAX_WORKSPACE_TERMINALS, MAX_WORKSPACES, MAX_ZEROWIDTH_PER_CELL,
    valid_activation_token,
};
pub use server::validate_server_msg;
