//! A server whose scripted terminals a test can lock.

use std::sync::Arc;

use witty_protocol::ClientMsg;
use witty_pty::testing::ScriptedSpawner;
use witty_server::ServerConfig;
use witty_term::ports::SharedTerm;

use super::{TestClient, TestServer, script};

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

/// `c` opens a tab beside its first and has the view that shows it: the router handled all `c` sent before.
pub fn open_tab(c: &mut TestClient) {
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_workspace(|w| w.tabs.len() == 2);
}
