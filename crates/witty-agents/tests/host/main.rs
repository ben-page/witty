//! The agent host thread: detection, file feeds, consent, the settings write and the hook socket.
//!
//! Detection by process needs a claude in the foreground; the test binary is not one, so the
//! host gets a fake [`ProcessLookup`](witty_core::ProcessLookup) that names the test's own pid
//! `claude` (or `bash`).
#![allow(clippy::unwrap_used, clippy::match_wild_err_arm)]

mod background;
mod claude;
mod codex;
mod consent;
mod cuts;
mod detection;
mod hooks;
mod messaging;
mod panics;
mod process;
mod roots;
mod scripted;
mod settings;
mod settings_guards;
mod support;
mod wake;
