//! When this server takes agents' calls: from when it serves until an upgrade's new server is ready for them. The
//! socket is not handed over, so the older server lets go of it before the new one binds it.

use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::Sender;
use parking_lot::Mutex;
use witty_agents::AgentService;

use super::ControlEvents;
use crate::router::RouterMsg;

/// The control socket, which the agent host serves. The router opens it and the takeover thread closes it: closing can
/// take over a second.
#[derive(Clone)]
pub(in crate::router) struct ControlSocket(Option<Arc<Socket>>);

struct Socket {
    service: Arc<dyn AgentService>,
    path: PathBuf,
    sink: Arc<ControlEvents>,
    /// The last handoff the socket was released for. Held while the socket opens or closes.
    released_for: Mutex<Option<u64>>,
}

impl ControlSocket {
    /// The socket at `path`, its calls going to the router's inbox `tx`; with no path there is none, and the rest does nothing.
    pub(in crate::router) fn new(
        service: Arc<dyn AgentService>,
        path: Option<PathBuf>,
        tx: &Sender<RouterMsg>,
    ) -> Self {
        Self(path.map(|path| {
            Arc::new(Socket {
                service,
                path,
                sink: Arc::new(ControlEvents::new(tx.clone())),
                released_for: Mutex::new(None),
            })
        }))
    }

    /// Takes calls from now on. Without the socket agents cannot message each other, which the agent host logs.
    pub(in crate::router) fn listen(&self) {
        if let Some(s) = &self.0 {
            let _guard = s.released_for.lock();
            s.listen();
        }
    }

    /// Lets go of the socket for the new server of handoff `id`. Blocks until the replies under way are written, over a
    /// second at most: never on the router's thread.
    pub(in crate::router) fn release(&self, id: u64) {
        if let Some(s) = &self.0 {
            let mut released_for = s.released_for.lock();
            *released_for = Some(id);
            s.service.release_control();
        }
    }

    /// Handoff `id` did not happen: takes calls again, unless the socket was released for a later one.
    pub(in crate::router) fn listen_again(&self, id: u64) {
        if let Some(s) = &self.0 {
            let released_for = s.released_for.lock();
            if *released_for == Some(id) {
                s.listen();
            }
        }
    }
}

impl Socket {
    fn listen(&self) {
        let sink = Arc::clone(&self.sink);
        let _ = self.service.listen_control(&self.path, sink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::router::RouterInbox;
    use crate::router::agents::tests::Recorder;

    fn socket() -> (ControlSocket, Arc<Recorder>) {
        let host = Arc::new(Recorder::default());
        let tx = RouterInbox::new().sender();
        let path = Some(PathBuf::from("control.sock"));
        (ControlSocket::new(host.clone(), path, &tx), host)
    }

    #[test]
    fn a_handoff_that_did_not_happen_opens_the_socket_again() {
        let (socket, host) = socket();
        socket.listen();
        assert!(host.takes_calls());
        socket.release(1);
        assert!(!host.takes_calls());
        socket.listen_again(1);
        assert!(host.takes_calls());
    }

    /// The thread of a handoff that ended can be late. By then the next one's new server may bind the socket.
    #[test]
    fn a_late_thread_does_not_take_the_socket_back() {
        let (socket, host) = socket();
        socket.listen();
        socket.release(1);
        socket.release(2);
        socket.listen_again(1);
        assert!(!host.takes_calls());
        socket.listen_again(2);
        assert!(host.takes_calls());
    }
}
