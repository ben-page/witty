//! The terminal ports: the traits the server drives its terminals through, and the types their
//! signatures name (ADR-0039).
//!
//! They live here, not in `jetty-core`, because they name this crate's [`TermState`](crate::TermState)
//! and [`TermEvent`](crate::TermEvent), and `jetty-core` depends on no other workspace crate.
//! `jetty-pty` implements them on a real PTY; its `testing` feature implements them on scripted
//! terminals. The server holds an `Arc<dyn TerminalSpawner>` and never names an implementation.

mod shared;
mod spawn;

pub use shared::{SharedTerm, TermGuard};
#[cfg(unix)]
pub use spawn::AdoptSpec;
pub use spawn::{EmulatorSettings, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner};
