//! Context providers for Jetty's server: what a terminal's folder belongs to.
//!
//! Today that is git ([`GitProvider`]): the repo (through git's common dir,
//! so every worktree of a repo shares one id), the worktree and the branch.
//! Providers implement `jetty_core::ContextProvider`, block only within
//! bounds (a timeout on the `git` child, a deadline on its spawn and on every
//! filesystem call), and run only on the context host's thread ([`HostSpawner`]
//! starts it), never on a PTY reader or the router. The router reaches the
//! host only through `jetty_core::ContextService`, whose sends never block.
//!
//! This crate depends on `jetty-core` and `jetty-platform` only. It must not
//! depend on the GUI, the wire protocol, the server or any other adapter.
#![forbid(unsafe_code)]

mod git;
mod host;
#[cfg(test)]
mod test_support;

/// The name of the prober thread each context prober starts (15 bytes at most: Linux cuts a longer name).
pub(crate) const PROBE_THREAD: &str = "jetty-ctx-probe";

pub use git::{GitConfig, GitProvider};
pub use host::{ContextHost, HostConfig, HostSpawner};
pub use jetty_platform::probe::ProbeGuard;
