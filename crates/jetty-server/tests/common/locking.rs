//! A server whose scripted terminals a test can lock.

use std::sync::Arc;

use jetty_pty::testing::ScriptedSpawner;
use jetty_server::ServerConfig;
use jetty_term::ports::SharedTerm;

use super::{TestServer, script};

/// A server on scripted terminals, whose states a test can lock as a PTY reader feeding a long
/// batch does.
pub struct Locking {
    pub server: TestServer,
    pub spawner: Arc<ScriptedSpawner>,
}

impl Locking {
    pub fn start() -> Self {
        Self::start_with(|_| {})
    }

    pub fn start_with(tweak: impl FnOnce(&mut ServerConfig)) -> Self {
        let (server, spawner) = TestServer::scripted_with(tweak);
        Self { server, spawner }
    }

    /// Terminal `t`'s state.
    pub fn state(&self, t: u64) -> SharedTerm {
        script(&self.spawner, t).shared()
    }
}
