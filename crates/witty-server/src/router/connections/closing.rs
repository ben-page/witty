//! Closing a connection: the last message, the watchdog that cuts a client
//! that stopped reading, and the sessions the router waits for at its end.

use std::thread;

use witty_core::WindowId;
use witty_protocol::ServerMsg;

use super::Connections;
use crate::client::ClientLink;
#[cfg(test)]
use crate::router::exit::SpawnThread;

impl Connections {
    /// Refuses a client that completed its handshake: it counts as come, and
    /// is told its window is closed.
    pub(in crate::router) fn refuse(&mut self, w: WindowId, link: ClientLink) {
        self.had_client = true;
        self.close(w, link, ServerMsg::WindowClosed);
    }

    /// Sends a client `last` (`WindowClosed`, or `HandedOff` to a launch
    /// whose request another window carried out) and lets its session end
    /// the connection.
    pub(in crate::router) fn close(&mut self, w: WindowId, link: ClientLink, last: ServerMsg) {
        let ClientLink {
            out,
            hangup,
            session,
            ..
        } = link;
        out.close(last);
        // A client that stopped reading would keep its session stuck in the
        // write: cut the connection after a grace period, or at once with no
        // watchdog, so the router's wait for the session stays bounded.
        let watched = hangup.clone();
        let grace = self.close_grace;
        let spawned = (self.spawn_watchdog)(
            format!("witty-close-{}", w.get()),
            Box::new(move || {
                thread::sleep(grace);
                watched.shutdown();
            }),
        );
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "could not start close watchdog; cutting the connection now");
            hangup.shutdown();
        }
        self.closing.retain(|h| !h.is_finished());
        self.closing.push(session);
        tracing::info!(window = w.get(), "window closed");
    }

    /// The sessions of the connections closed so far, to wait for.
    pub(in crate::router) fn take_closing(&mut self) -> Vec<thread::JoinHandle<()>> {
        std::mem::take(&mut self.closing)
    }

    /// Starts each closing window's watchdog with `spawn` instead.
    #[cfg(test)]
    pub(in crate::router) fn set_spawn_watchdog(&mut self, spawn: SpawnThread) {
        self.spawn_watchdog = spawn;
    }
}
