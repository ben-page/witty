//! A server for tests (feature `testing`; shipped builds do not compile it):
//! [`ServerConfig::for_tests`] starts scripted terminals
//! ([`witty_pty::testing`]) and stores nothing.

pub mod keeper;

use witty_core::{SessionRecord, SessionStore, StoreError};
use witty_pty::testing::ScriptedSpawner;

pub use crate::helper::conformance as helper;
use crate::{LiveSettings, ServerConfig};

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

impl ServerConfig {
    /// [`ServerConfig::new`] with a fresh [`ScriptedSpawner`] (its terminals
    /// run no program) running `sh`, and a store that discards: no context,
    /// no agents, no tray helper, default intervals.
    #[must_use]
    pub fn for_tests() -> Self {
        Self::new(
            Box::new(NullStore),
            ScriptedSpawner::new(),
            LiveSettings::new(vec!["sh".to_owned()]),
        )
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
