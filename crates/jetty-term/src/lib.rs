//! Adapts the `jetty-vt` engine to Jetty: engine policy, event policies, wire rows and positions.
//!
//! [`TermState`] owns one emulated terminal. The server keeps it in a [`ports::SharedTerm`]: the
//! PTY reader [`TermState::feed`]s bytes under the lock, and a session thread takes damage and
//! [`TermState::snapshot_rows`] under the lock, then runs [`encode_rows`] outside it.
//! [`ports`] holds the traits the server drives terminals through; `jetty-pty` implements them.
//! No threads, PTYs or sockets live here.
//!
//! This crate depends on `jetty-vt`, `jetty-protocol` and `jetty-core` only. It must not depend on `jetty-pty`,
//! the platform, the server or the GUI.
#![forbid(unsafe_code)]
// Tests fill wire structs from `Default` and set the fields a case needs.
#![cfg_attr(test, allow(clippy::field_reassign_with_default))]

mod batch;
mod decode;
mod encode;
mod events;
mod input;
mod marks;
mod modes;
mod notify;
mod policy;
pub mod ports;
mod program_status;
mod query;
mod term;
mod wire;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

#[cfg(test)]
mod tests;

pub use batch::{
    EventBatch, MAX_BATCH_BELLS, MAX_BATCH_EVENTS, MAX_BATCH_NOTIFICATIONS, MAX_BATCH_REPLY_BYTES,
    MAX_BATCH_SHELL_MARKS, MAX_BATCH_STATUS_REPORTS, separates_bells, separates_reports,
};
pub use encode::{RawRows, encode_rows};
pub use events::{is_local_host, sanitize_title};
pub use input::InputModes;
pub use jetty_vt::LineText;
pub use query::{Chunk, QueryError, RawHit, Search, SearchError, SpanStep, WordWalk};
pub use term::{DamageKind, TermEvent, TermState};
