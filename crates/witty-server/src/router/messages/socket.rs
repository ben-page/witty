//! When this server takes agents' calls: from when it serves until an upgrade's new server is ready for them. The
//! socket is not handed over, so the older server lets go of it before the new one binds it.

use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, bounded};
use parking_lot::Mutex;
use witty_agents::AgentService;

use super::ControlEvents;
use crate::router::RouterMsg;

/// How long after a failure the socket is tried again. Each later wait is twice the one before, up to [`RETRY_MOST`].
const RETRY_FIRST: Duration = Duration::from_millis(250);
const RETRY_MOST: Duration = Duration::from_secs(60);

/// The control socket, which the agent host serves. The router opens it and the takeover thread closes it: closing can
/// take over a second. One that does not open is tried again on a thread of its own.
#[derive(Clone)]
pub(in crate::router) struct ControlSocket(Option<Arc<Socket>>);

struct Socket {
    service: Arc<dyn AgentService>,
    path: PathBuf,
    sink: Arc<ControlEvents>,
    /// Told when it does not open, and when it does after that.
    router: Sender<RouterMsg>,
    retry_first: Duration,
    /// Held while the socket opens or closes.
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The last handoff the socket was released for.
    released_for: Option<u64>,
    /// While the socket is tried again: the thread that does ends once this is dropped.
    retry: Option<Sender<Infallible>>,
}

impl ControlSocket {
    /// The socket at `path`, its calls going to the router's inbox `tx`; with no path there is none, and the rest does nothing.
    pub(in crate::router) fn new(
        service: Arc<dyn AgentService>,
        path: Option<PathBuf>,
        tx: &Sender<RouterMsg>,
    ) -> Self {
        Self::retrying_after(RETRY_FIRST, service, path, tx)
    }

    fn retrying_after(
        retry_first: Duration,
        service: Arc<dyn AgentService>,
        path: Option<PathBuf>,
        tx: &Sender<RouterMsg>,
    ) -> Self {
        Self(path.map(|path| {
            Arc::new(Socket {
                service,
                path,
                sink: Arc::new(ControlEvents::new(tx.clone())),
                router: tx.clone(),
                retry_first,
                state: Mutex::default(),
            })
        }))
    }

    /// Takes calls from now on. Without the socket agents cannot message each other: the agent host logs why, the router
    /// is told, and it is tried again until it opens.
    pub(in crate::router) fn listen(&self) {
        if let Some(s) = &self.0 {
            s.listen(&mut s.state.lock());
        }
    }

    /// Lets go of the socket for the new server of handoff `id`. Blocks until the replies under way are written, over a
    /// second at most: never on the router's thread.
    pub(in crate::router) fn release(&self, id: u64) {
        if let Some(s) = &self.0 {
            let mut state = s.state.lock();
            state.released_for = Some(id);
            state.retry = None;
            s.service.release_control();
        }
    }

    /// Handoff `id` did not happen: takes calls again, unless the socket was released for a later one.
    pub(in crate::router) fn listen_again(&self, id: u64) {
        if let Some(s) = &self.0 {
            let mut state = s.state.lock();
            if state.released_for == Some(id) {
                s.listen(&mut state);
            }
        }
    }
}

impl Socket {
    fn open(&self) -> bool {
        let sink = Arc::clone(&self.sink);
        self.service.listen_control(&self.path, sink)
    }

    fn listen(self: &Arc<Self>, state: &mut State) {
        if self.open() {
            return;
        }
        let _ = self.router.send(RouterMsg::ControlSocket { open: false });
        let (retry, ended) = bounded(0);
        let (socket, first) = (Arc::downgrade(self), self.retry_first);
        let thread = thread::Builder::new()
            .name("witty-control-retry".into())
            .spawn(move || open_later(&socket, &ended, first));
        match thread {
            Ok(_) => state.retry = Some(retry),
            Err(e) => tracing::warn!(error = %e, "the control socket is not tried again"),
        }
    }
}

/// Tries to open `socket` until it does, `first` from now and then ever less often. Ends early once `ended` disconnects:
/// the socket was let go of, or the server has ended.
fn open_later(socket: &Weak<Socket>, ended: &Receiver<Infallible>, first: Duration) {
    let mut wait = first;
    while ended.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
        let Some(s) = socket.upgrade() else { return };
        let mut state = s.state.lock();
        // It was let go of while this waited for the lock.
        if ended.try_recv() == Err(TryRecvError::Disconnected) {
            return;
        }
        if s.open() {
            state.retry = None;
            tracing::info!("the control socket is open now");
            let _ = s.router.send(RouterMsg::ControlSocket { open: true });
            return;
        }
        wait = (wait * 2).min(RETRY_MOST);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::router::RouterInbox;
    use crate::router::agents::tests::Recorder;
    use crate::router::test_support::LIVENESS;

    fn socket() -> (ControlSocket, Arc<Recorder>) {
        let host = Arc::new(Recorder::default());
        host.open_control_after(0);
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

    /// A socket that fails to open the next `failures` times, is tried again after `retry`, and tells the receiver.
    fn failing(
        failures: usize,
        retry: Duration,
    ) -> (ControlSocket, Arc<Recorder>, Receiver<RouterMsg>) {
        let host = Arc::new(Recorder::default());
        host.open_control_after(failures);
        let (tx, told) = crossbeam_channel::unbounded();
        let path = Some(PathBuf::from("control.sock"));
        let socket = ControlSocket::retrying_after(retry, host.clone(), path, &tx);
        (socket, host, told)
    }

    fn open_as_told(told: &Receiver<RouterMsg>) -> bool {
        match told.recv_timeout(LIVENESS).expect("the router is told") {
            RouterMsg::ControlSocket { open } => open,
            _ => panic!("not about the socket"),
        }
    }

    #[test]
    fn a_socket_that_does_not_open_after_an_upgrade_is_tried_until_it_does() {
        let (socket, host, told) = failing(0, Duration::from_millis(1));
        socket.listen();
        socket.release(1);
        host.open_control_after(4);
        socket.listen_again(1);
        assert!(!open_as_told(&told));
        assert!(open_as_told(&told));
        assert!(host.takes_calls());
        assert!(told.is_empty(), "each is told once");
        // It can be let go of as any other.
        socket.release(2);
        assert!(!host.takes_calls());
    }

    /// The next upgrade's new server is to bind the socket: nothing may take it back.
    #[test]
    fn a_socket_let_go_of_is_not_tried_again() {
        let (socket, host, told) = failing(1, Duration::from_millis(30));
        socket.listen();
        assert!(!open_as_told(&told));
        let s = socket.0.as_ref().expect("a socket");
        {
            // The thread's wait ends while the socket is being let go of.
            let mut state = s.state.lock();
            thread::sleep(Duration::from_millis(60));
            state.retry = None;
        }
        // Its end of the channel goes with the thread, which then holds no socket.
        let deadline = std::time::Instant::now() + LIVENESS;
        while Arc::weak_count(s) > 0 {
            assert!(std::time::Instant::now() < deadline, "the thread goes on");
            thread::sleep(Duration::from_millis(1));
        }
        assert!(!host.takes_calls());
        assert!(told.is_empty());
    }

    #[test]
    fn a_server_that_ends_leaves_no_thread_trying() {
        let (socket, _host, told) = failing(1, Duration::from_secs(3600));
        socket.listen();
        assert!(!open_as_told(&told));
        let weak = Arc::downgrade(socket.0.as_ref().expect("a socket"));
        drop(socket);
        let deadline = std::time::Instant::now() + LIVENESS;
        while weak.weak_count() > 0 && weak.strong_count() > 0 {
            assert!(std::time::Instant::now() < deadline, "the thread waits on");
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            told.recv_timeout(LIVENESS).err(),
            Some(RecvTimeoutError::Disconnected)
        );
    }
}
