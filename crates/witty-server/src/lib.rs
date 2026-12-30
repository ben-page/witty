//! Witty server orchestration: wires the model (`witty-core`), terminals
//! (`witty-pty`, `witty-term`), the wire protocol and the platform socket
//! into a running server.
//!
//! The main threads (the ADR "The server's threads, and who takes a terminal's lock" lists them all):
//! - **accept**: accepts connections; one short-lived **handshake** thread
//!   per connection (peer check, 2 s `Hello` timeout). The router stops it
//!   as soon as it decides to exit, before it closes any window.
//! - per client, a **reader** (decode, validate, forward) and a **session**
//!   thread (feedback-paced pushes, the client's scrolls, resizes and queries
//!   of terminal text, and every socket write for that client).
//! - one **router** thread that owns the [`witty_core::Model`] and the
//!   terminal handles. It never takes a terminal's lock.
//! - one **installed** thread that checks for installed agents and shells on request.
//! - during an upgrade (ADR-0037), one **takeover** thread that speaks the
//!   takeover protocol to the other build's server (the newer one, or, in a
//!   server started by [`take_over`], the older one); the router bounds it.
//!
//! This crate makes no system call of its own and uses no OS service (that is
//! `witty-platform`), and does no construction of concrete adapters:
//! [`ServerConfig`] receives them from the composition root (`apps/server`).
//! It is Unix-only: it names std's Unix descriptor type (`OwnedFd`) without a
//! `#[cfg(unix)]` gate, which the Windows port adds (standards §1.1).
//!
//! It does not depend on `witty-config` and never reads `config.toml`:
//! `apps/server` loads and watches the file and maps the server's settings into
//! a [`LiveSettings`], given in [`ServerConfig::settings`] at start and sent on
//! [`ServerConfig::live`] on each reload. Profiles are resolved by the client
//! and arrive as launch specs.
// Tests fill wire structs from `Default` and set the fields a case needs.
#![cfg_attr(test, allow(clippy::field_reassign_with_default))]

mod client;
mod config;
mod copy;
mod damage;
mod error;
mod helper;
mod installed;
mod intervals;
mod join;
mod keeper;
mod latency;
mod layout_saver;
mod listener;
mod output_activity;
mod overview_view;
mod persist;
mod query;
mod router;
mod run;
mod session;
mod shell;
mod term_op;
#[cfg(feature = "testing")]
pub mod testing;
mod upgrade;
mod view;

pub use client::QueueBudget;
pub use config::{
    ClipboardWrites, ExitWaits, LiveSettings, NoContext, NoLayouts, NoMailbox, ServerConfig,
    ServerLocks,
};
pub use copy::MAX_SELECTION_BYTES;
pub use error::ServerError;
pub use helper::{HelperEnd, HelperExit, HelperLauncher};
pub use installed::Discovery;
pub use intervals::{Intervals, REATTACH_WAIT, RELAUNCH_FLUSH, TAKEOVER_STATE_WAIT};
pub use keeper::EndedOrphan;
pub use keeper::{KeeperEvents, NoKeeper, Orphan, TakeIncomplete, TakenOrphans, TerminalKeeper};
pub use listener::HANDSHAKE_TIMEOUT;
pub use persist::STORE_WAIT;
pub use router::{AgentEvents, ControlEvents, NoAgents, RouterInbox};
pub use run::{Served, run, run_with_shutdown, take_over};
pub use shell::shell_choice;
pub use upgrade::{BindOwn, InstallIntegration, Listeners, TakeoverStage, Upgrade};

/// This server's build: what its `ServerInfo` tells the keeper and its takeover `Welcome` tells the other server.
pub const BUILD: &str = env!("CARGO_PKG_VERSION");
