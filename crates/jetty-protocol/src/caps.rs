//! Size caps for peer-supplied data and the validation that enforces them.

mod client;
mod limits;
mod server;
#[cfg(test)]
mod tests;

pub use client::{valid_client_env_value, validate_client_msg};
pub use limits::{
    CapError, MAX_ACTIVATION_TOKEN, MAX_ACTIVITY_ENTRIES, MAX_ACTIVITY_OUTPUT, MAX_AGENT_ID,
    MAX_ARG, MAX_ARGS, MAX_COMMAND, MAX_CONSENT_TEXT, MAX_DESKTOP_HINT, MAX_DIM, MAX_ENV,
    MAX_FRAME, MAX_INPUT, MAX_KEY_TEXT, MAX_LAYOUT_NODES, MAX_LINK_BYTES, MAX_LINK_RANGES,
    MAX_NOTIFY_BODY, MAX_NOTIFY_TITLE, MAX_OVERVIEW_TERMINALS, MAX_PASTE, MAX_SEARCH_ERROR,
    MAX_SEARCH_PATTERN, MAX_STATUS_MSG, MAX_TITLE, MAX_VISIBLE_MATCHES, MAX_WORD_CHARS,
    MAX_WORKSPACES, MAX_ZEROWIDTH_PER_CELL, valid_activation_token,
};
pub use server::validate_server_msg;
