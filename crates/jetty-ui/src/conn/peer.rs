//! The test end of a connection: [`Peer`] plays the server's reader and
//! writer threads over [`Connection::pair`]'s in-memory channels, with no
//! thread and no wait. Tests and the benches' headless window
//! (`ClientApp::headless`) run over one.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use crossbeam_channel::{Receiver, Sender, unbounded};
use jetty_protocol::{AttachTo, ClientMsg, ServerMsg};

use super::threads::{Out, handle};
use super::{Close, ConnState, Connection, Incoming, Repaint, Shared, lock};

/// The test end of [`Connection::pair`]: plays the server's reader and
/// writer threads. Clones share the same ends. Public, unlisted, only for the
/// benches' headless window (`ClientApp::headless`): it is not API.
#[doc(hidden)]
#[derive(Clone)]
pub struct Peer {
    shared: Arc<Shared>,
    to_window: Sender<Incoming>,
    from_window: Receiver<Out>,
    repaint: Arc<Repaint>,
}

impl Peer {
    /// The server sends `msg`: handled as the reader handles a message after
    /// the handshake (checked; `WindowClosed` and `HandedOff` end the
    /// connection; the rest wait for the window's `drain`). Once the
    /// connection ended it is dropped, as the reader has stopped.
    #[doc(hidden)]
    pub fn deliver(&self, msg: ServerMsg) {
        // The reader stops at the end: nothing after it reaches the window.
        if !self.shared.live() {
            return;
        }
        let _ = handle(msg, &self.shared, &self.to_window);
        self.repaint.call();
    }

    /// The server welcomed the window at protocol `proto`; a connection
    /// that already ended stays ended.
    pub(crate) fn ready(&self, proto: u32) {
        {
            let mut state = lock(&self.shared.state);
            if *state != ConnState::Connecting {
                return;
            }
            self.shared.proto.store(proto, Ordering::SeqCst);
            *state = ConnState::Ready;
        }
        self.repaint.call();
    }

    /// The connection ends as `state`, as the reader ends it: the state,
    /// then [`Incoming::End`] behind what was delivered before. A connection
    /// that already ended stays as it ended, with its one end.
    #[cfg(test)]
    pub(crate) fn end(&self, state: ConnState) {
        if !self.shared.live() {
            return;
        }
        self.shared.end_with(state, &self.to_window);
        self.repaint.call();
    }

    /// What the window sent since the last call, in order: the messages
    /// only (a pair's flush queues no marker).
    #[doc(hidden)]
    pub fn sent(&self) -> Vec<ClientMsg> {
        self.from_window
            .try_iter()
            .filter_map(|out| match out {
                Out::Msg(msg) => Some(msg),
                Out::Flush(_) => None,
            })
            .collect()
    }
}

impl Close for Peer {
    fn close(&self) {}
}

impl Connection {
    /// A connection over an in-memory pair, connecting (call
    /// [`Peer::ready`]), with no thread and no wait: the window's side is
    /// this `Connection`, the server's is the [`Peer`]. It has no writer, so
    /// its [`Connection::flush`] is `true` at once. Tests and the
    /// benches' headless window (`ClientApp::headless`) run over one.
    pub(crate) fn pair() -> (Self, Peer) {
        let (out, from_window) = unbounded();
        let (to_window, incoming) = unbounded();
        let shared = Arc::new(Shared::new());
        let repaint: Arc<Repaint> = Arc::new(Repaint(Mutex::new(Box::new(|| {}))));
        let peer = Peer {
            shared: Arc::clone(&shared),
            to_window,
            from_window,
            repaint: Arc::clone(&repaint),
        };
        let conn = Self {
            close: Arc::new(peer.clone()),
            server: None,
            server_pid: None,
            shared,
            out,
            writer: false,
            incoming,
            repaint,
            attach: AttachTo::Default,
        };
        (conn, peer)
    }

    /// The test end of a connection made by [`Self::pair`]; `None` for one
    /// over a real transport.
    #[cfg(test)]
    pub(crate) fn peer(&self) -> Option<Peer> {
        (&*self.close as &dyn std::any::Any)
            .downcast_ref::<Peer>()
            .cloned()
    }
}
