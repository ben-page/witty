//! A server for tests (feature `testing`; shipped builds do not compile it):
//! [`ServerConfig::for_tests`] starts scripted terminals
//! ([`witty_pty::testing`]) and stores nothing. [`ExitWaits::for_tests`] and
//! [`Intervals::for_tests`] lengthen the limits a loaded machine reaches.

pub mod keeper;

use std::time::Duration;

use witty_core::{SessionRecord, SessionStore, StoreError};
use witty_pty::testing::ScriptedSpawner;

pub use crate::helper::conformance as helper;
use crate::{ExitWaits, Intervals, LiveSettings, ServerConfig};

/// A [`SessionStore`] that discards: it loads nothing and saves nothing.
struct NullStore;

impl SessionStore for NullStore {
    fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
        Ok(Vec::new())
    }
    fn save(&self, _items: &[SessionRecord]) -> Result<(), StoreError> {
        Ok(())
    }
}

/// A limit that only bounds a hang: longer than any wait of a test.
const BOUND: Duration = Duration::from_secs(60);

impl ExitWaits {
    /// [`ExitWaits::default`], with a handshake limit that only bounds a hang.
    /// The production one ([`HANDSHAKE_TIMEOUT`](crate::HANDSHAKE_TIMEOUT))
    /// passes on a loaded machine before a client's `Attach` is read, and the
    /// server then drops a client that did nothing wrong. A test of the limit
    /// itself sets its own.
    #[must_use]
    pub fn for_tests() -> Self {
        Self {
            handshake: BOUND,
            ..Self::default()
        }
    }
}

impl Intervals {
    /// [`Intervals::default`], with a limit on a terminal's start that only
    /// bounds a hang. A loaded machine can take longer than the production one
    /// to run the start's thread: the router then gives the start up, which
    /// closes a window attaching with its first terminal and leaves out a new
    /// tab. A test of the limit itself sets its own.
    #[must_use]
    pub fn for_tests() -> Self {
        Self {
            start_wait: BOUND,
            ..Self::default()
        }
    }
}

impl ServerConfig {
    /// [`ServerConfig::new`] with a fresh [`ScriptedSpawner`] (its terminals
    /// run no program) running `sh`, and a store that discards: no context,
    /// no agents, no tray helper, and the limits of [`Intervals::for_tests`]
    /// and [`ExitWaits::for_tests`].
    #[must_use]
    pub fn for_tests() -> Self {
        let mut cfg = Self::new(
            Box::new(NullStore),
            ScriptedSpawner::new(),
            LiveSettings::new(vec!["sh".to_owned()]),
        );
        cfg.intervals = Intervals::for_tests();
        cfg.exit_waits = ExitWaits::for_tests();
        cfg
    }
}

#[cfg(test)]
mod tests {
    use witty_core::conformance::{Retention, session_store_conformance};

    use super::NullStore;

    #[test]
    fn no_keeper_contract() {
        use super::keeper;
        use crate::NoKeeper;
        keeper::empty_start(&NoKeeper, false);
        keeper::registration(&NoKeeper, || None);
        keeper::refused_upgrade(&NoKeeper);
    }

    #[test]
    fn the_null_store_meets_the_store_contract() {
        session_store_conformance(|| NullStore, Retention::Discards);
    }
}
