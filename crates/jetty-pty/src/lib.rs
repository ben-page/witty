//! PTY adapter: spawns a shell in a pseudo-terminal and runs one reader/parser
//! thread and one writer thread per terminal.
//!
//! It implements `jetty-term`'s terminal ports ([`TerminalSpawner`],
//! [`TerminalIo`], [`TerminalSink`]; ADR-0039). The server depends on those
//! traits and wires [`PtySpawner`] at its composition root, so tests can
//! substitute fakes. With the `testing` feature, `testing::ScriptedSpawner`
//! starts terminals whose output a test scripts. This crate depends on
//! `jetty-term`, `jetty-platform` (feature `pty`) and `jetty-core` only; it
//! must not depend on `jetty-protocol` directly, nor on the server or the
//! GUI.
//!
//! [`TerminalSpawner`]: jetty_term::ports::TerminalSpawner
//! [`TerminalIo`]: jetty_term::ports::TerminalIo
//! [`TerminalSink`]: jetty_term::ports::TerminalSink
//!
//! It also ships the shell integration scripts ([`install_shell_integration`],
//! [`prepare_shell`]). Every script (bash, zsh, fish) keeps one contract, and a
//! change to any of them keeps it for all:
//! - it does nothing unless the shell is interactive and the terminal's nonce
//!   is set, and it loads at most once per shell, however often it is sourced;
//! - it takes the nonce out of the environment before the user's startup files
//!   run, so nothing they start inherits it;
//! - it emits only OSC 133/633 marks carrying the nonce and OSC 7, and prints
//!   nothing else: no prompt changes, no output;
//! - it is safe under `set -u`, leaves `$?` as the user's command set it, and
//!   adds its hooks to the user's own (`PROMPT_COMMAND`, `precmd_functions`,
//!   fish events) instead of replacing them.
#![forbid(unsafe_code)]

mod adopt;
mod env;
mod feed;
mod gate;
mod integration;
mod io;
#[cfg(feature = "testing")]
pub mod testing;

pub use integration::{
    Injected, InstallError, IntegrationDir, ShellKind, install_shell_integration, prepare_shell,
    wrap_in_shell,
};
// Public only so the integration tests (`tests/pty.rs`) can wait out the grace period.
pub use adopt::EXIT_CODE_WAIT;
// The bound a handoff that pauses every terminal sets `TerminalIo::await_pause`'s deadline by.
pub use gate::PAUSE_WAIT;
#[doc(hidden)]
pub use io::KILL_GRACE;
pub use io::{PtySpawner, TerminalHandle};
