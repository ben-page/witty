//! The router's inbox, made before anything that sends into it.

use crossbeam_channel::{Receiver, Sender, unbounded};

use super::{AgentEvents, ControlEvents, RouterMsg};
use crate::KeeperEvents;

/// The router's inbox: the channel through which the sessions, the terminals, the services and
/// the agent host send the router its work. The composition root makes it first, gives the agent
/// host its [`AgentEvents`] from it, and puts it in
/// [`ServerConfig::inbox`](crate::ServerConfig::inbox); the router takes it when the server
/// starts. Anything sent before then waits in it.
pub struct RouterInbox {
    tx: Sender<RouterMsg>,
    rx: Receiver<RouterMsg>,
}

impl RouterInbox {
    /// An empty inbox (unbounded: sending never blocks).
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = unbounded();
        Self { tx, rx }
    }

    /// The agent host's sink into this inbox.
    #[must_use]
    pub fn agent_events(&self) -> AgentEvents {
        AgentEvents::new(self.tx.clone())
    }

    /// The control socket's sink into this inbox.
    #[must_use]
    pub fn control_sink(&self) -> ControlEvents {
        ControlEvents::new(self.tx.clone())
    }

    /// The keeper connection's sink into this inbox.
    #[must_use]
    pub fn keeper_events(&self) -> KeeperEvents {
        KeeperEvents::new(self.tx.clone())
    }

    /// A sender into this inbox.
    pub(crate) fn sender(&self) -> Sender<RouterMsg> {
        self.tx.clone()
    }

    /// The inbox's two ends, for the router.
    pub(crate) fn into_parts(self) -> (Sender<RouterMsg>, Receiver<RouterMsg>) {
        (self.tx, self.rx)
    }
}

impl Default for RouterInbox {
    fn default() -> Self {
        Self::new()
    }
}
