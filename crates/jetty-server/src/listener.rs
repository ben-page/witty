//! The accept loop, the per-connection handshake (`handshake`), and stopping both.
//!
//! The accept loop only accepts: each connection gets its own handshake
//! thread, so a silent or slow peer can never delay another client. The
//! router stops listening ([`Listening::stop`]) as soon as it decides to
//! exit, before it closes any window.

use std::convert::Infallible;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};
use jetty_core::WindowId;
use jetty_platform::{Listener, accept, listener_fd, listener_into_fd, wake_accept};
use parking_lot::{Mutex, RwLock};

use crate::client::QueueBudget;
use crate::join::{Joined, join_within};
use crate::latency::KeyStamps;
use crate::router::RouterMsg;

mod handshake;

use handshake::handshake;

/// A client must complete the handshake (`Hello`, then `Attach`) within this
/// time in total, however slowly it sends (`ExitWaits::handshake` in
/// production).
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
/// Pause after a failed `accept` (e.g. out of file descriptors).
const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);

/// How long [`Listening::stop`] waits for handshakes writing `Welcome`.
const WELCOME_STOP_WAIT: Duration = Duration::from_secs(1);
/// How long [`Listening::stop`] waits for the woken accept thread to end.
const ACCEPT_STOP_WAIT: Duration = Duration::from_secs(1);

/// Stops an accept loop: `shutdown_listener` in production; a test injects
/// its failure.
pub(crate) type ShutdownListener = fn(&Listener) -> io::Result<()>;

/// Whether handshakes may still send `Welcome`: once the server is exiting,
/// none does.
struct Welcoming {
    exiting: AtomicBool,
    /// Held (shared) by each handshake while it checks `exiting` and writes
    /// `Welcome`, so [`close`](Self::close) can wait for those in flight.
    fence: RwLock<()>,
    /// How long [`close`](Self::close) waits for them
    /// ([`WELCOME_STOP_WAIT`] in production).
    wait: Duration,
    /// How long a connection has for its whole handshake
    /// ([`HANDSHAKE_TIMEOUT`] in production).
    handshake: Duration,
    /// Cloned into each welcomed handshake ([`Welcomed`]); `None` once
    /// [`close`](Self::close) began. Its receiver
    /// ([`Listening::welcomed`]) then disconnects once every handshake
    /// welcomed before the close has handed its window to the router or
    /// given up.
    welcomed: Mutex<Option<Sender<Infallible>>>,
}

/// Held by a handshake from its `Welcome` until it has handed its window to
/// the router (`RouterMsg::Attach`) or given up (see [`Welcoming`]).
struct Welcomed {
    _held: Sender<Infallible>,
}

impl Welcoming {
    /// The fence's `wait` and each `handshake`'s deadline, and the receiver
    /// that disconnects once the server is exiting and every welcomed
    /// handshake is done.
    fn new(wait: Duration, handshake: Duration) -> (Self, Receiver<Infallible>) {
        let (tx, rx) = bounded::<Infallible>(0);
        let welcoming = Self {
            exiting: AtomicBool::new(false),
            fence: RwLock::new(()),
            wait,
            handshake,
            welcomed: Mutex::new(Some(tx)),
        };
        (welcoming, rx)
    }

    /// Runs `send` (the `Welcome` write) unless the server is exiting. The
    /// returned [`Welcomed`] is taken before `send`, under the fence and
    /// before [`close`](Self::close) drops the sender, so the welcomed
    /// receiver waits for it.
    fn welcome<R>(&self, send: impl FnOnce() -> R) -> Option<(R, Welcomed)> {
        let _fence = self.fence.read();
        if self.exiting.load(Ordering::Acquire) {
            return None;
        }
        // `None` once `close` began: no `Welcome` then either.
        let held = self.welcomed.lock().clone()?;
        Some((send(), Welcomed { _held: held }))
    }

    fn is_exiting(&self) -> bool {
        self.exiting.load(Ordering::Acquire)
    }

    /// From now on no handshake sends `Welcome`. Waits for one being
    /// written, at most its wait (a `Welcome` fits an empty
    /// socket buffer, so the wait is short).
    fn close(&self) {
        self.exiting.store(true, Ordering::Release);
        // Lets the welcomed receiver disconnect once the handshakes holding
        // a clone are done.
        drop(self.welcomed.lock().take());
        if self.fence.try_write_for(self.wait).is_none() {
            tracing::warn!("a handshake is still writing Welcome; going on");
        }
    }
}

/// The listener and its accept thread, until the router stops them.
///
/// Only [`stop`](Self::stop) drops the listener, which removes its socket
/// file by path: if the accept thread cannot be woken or joined, the
/// listener is kept open until the process exits instead, so the thread can
/// never drop it later and remove a newer server's file at the same path.
/// An upgrade [releases](Self::release) it instead, the file kept.
pub(crate) struct Listening {
    listener: Option<Arc<Listener>>,
    accept: Option<thread::JoinHandle<()>>,
    /// Disconnected once the accept thread has ended (nothing is ever sent).
    ended: Receiver<Infallible>,
    welcoming: Arc<Welcoming>,
    /// See [`welcomed`](Self::welcomed).
    welcomed: Receiver<Infallible>,
    shutdown: ShutdownListener,
    /// How long [`stop`](Self::stop) waits for the woken accept thread to
    /// end ([`ACCEPT_STOP_WAIT`] in production).
    accept_wait: Duration,
}

/// What [`Listening::start`] needs besides the listener, kept by a server that starts listening only later: an
/// upgrade's new server, once the older one released its listeners (ADR-0037).
pub(crate) struct ListenPlan {
    pub(crate) router: Sender<RouterMsg>,
    pub(crate) epoch: Instant,
    pub(crate) budget: QueueBudget,
    pub(crate) latency: Arc<KeyStamps>,
    pub(crate) shutdown: ShutdownListener,
    pub(crate) handshake: Duration,
}

impl ListenPlan {
    /// [`Listening::start`] on `listener`.
    ///
    /// # Errors
    /// As [`Listening::start`].
    pub(crate) fn start(self, listener: Listener) -> io::Result<Listening> {
        Listening::start(
            listener,
            self.router,
            self.epoch,
            self.budget,
            self.latency,
            self.shutdown,
            self.handshake,
        )
    }
}

impl Listening {
    /// Starts the accept thread on `listener`; `shutdown` is what
    /// [`stop`](Self::stop) wakes it with, and each connection has
    /// `handshake` for its whole handshake.
    ///
    /// # Errors
    /// The thread could not be started (the listener is dropped).
    pub(crate) fn start(
        listener: Listener,
        router: Sender<RouterMsg>,
        epoch: Instant,
        budget: QueueBudget,
        latency: Arc<KeyStamps>,
        shutdown: ShutdownListener,
        handshake: Duration,
    ) -> io::Result<Self> {
        let listener = Arc::new(listener);
        let (welcoming, welcomed) = Welcoming::new(WELCOME_STOP_WAIT, handshake);
        let welcoming = Arc::new(welcoming);
        let (ended_tx, ended) = bounded::<Infallible>(0);
        let accept = thread::Builder::new().name("jetty-accept".into()).spawn({
            let listener = Arc::clone(&listener);
            let welcoming = Arc::clone(&welcoming);
            move || {
                // Dropped after this thread's handle on the listener: a
                // closure's captures drop after its body's locals, so the
                // listener is rebound below this.
                let _ended = ended_tx;
                let listener = listener;
                accept_loop(&listener, &router, &welcoming, epoch, budget, &latency);
            }
        })?;
        Ok(Self {
            listener: Some(listener),
            accept: Some(accept),
            ended,
            welcoming,
            welcomed,
            shutdown,
            accept_wait: ACCEPT_STOP_WAIT,
        })
    }

    /// A receiver that disconnects (nothing is ever sent) once listening
    /// has stopped and every handshake that sent `Welcome` before the stop
    /// has sent its window to the router (`RouterMsg::Attach`) or given up:
    /// each gives up by its deadline (its `handshake` wait).
    pub(crate) fn welcomed(&self) -> Receiver<Infallible> {
        self.welcomed.clone()
    }

    /// Stops listening: no handshake sends `Welcome` from here on, the accept
    /// thread is woken and joined, and the listener is dropped (its socket
    /// file removed), so a new server can start on the same path.
    /// Idempotent. Every wait is bounded: if the listener cannot be shut
    /// down, or its accept thread does not end within its wait
    /// ([`ACCEPT_STOP_WAIT`]), the thread is left running (not joined) and
    /// the listener is kept open, its file left for the next `listen_at` to
    /// replace.
    /// A panic in the shutdown call keeps the listener open too, and goes
    /// on.
    pub(crate) fn stop(&mut self) {
        let Some(listener) = self.listener.take() else {
            return;
        };
        let held = KeptUnlessReleased(Some(listener));
        self.welcoming.close();
        if let Err(e) = held.0.as_deref().map_or(Ok(()), self.shutdown) {
            tracing::error!(error = %e, "could not stop the accept loop; leaving it running");
            held.keep_open();
            return;
        }
        match join_within(&self.ended, self.accept.take(), self.accept_wait) {
            Joined::Ended { panicked } => {
                if panicked {
                    tracing::error!("the accept thread panicked");
                }
                // The last handle: this removes the socket file.
                drop(held.release());
            }
            Joined::TimedOut => {
                tracing::error!("the accept thread did not stop; leaving it running");
                held.keep_open();
            }
        }
    }

    /// The listening socket, while listening.
    pub(crate) fn listener_fd(&self) -> Option<BorrowedFd<'_>> {
        self.listener.as_deref().map(listener_fd)
    }

    /// An upgrade is done (ADR-0037): stops listening here while the socket goes on listening for the new server,
    /// which holds a copy. As [`stop`](Self::stop), no handshake sends `Welcome` from here on and the accept thread
    /// is joined (bounded), but it is woken without shutting the socket down, and the socket file is kept: the
    /// socket's descriptor is returned for the caller to close. `None` when listening had stopped, or when the
    /// accept thread could not be woken or did not end in time: the listener is then kept open until the process
    /// exits (as `stop` keeps it), so no later drop removes the file.
    pub(crate) fn release(mut self) -> Option<OwnedFd> {
        let listener = self.listener.take()?;
        let held = KeptUnlessReleased(Some(listener));
        self.welcoming.close();
        if let Err(e) = held.0.as_deref().map_or(Ok(()), wake_accept) {
            tracing::error!(error = %e, "could not wake the accept loop; leaving it running");
            held.keep_open();
            return None;
        }
        match join_within(&self.ended, self.accept.take(), self.accept_wait) {
            Joined::Ended { panicked } => {
                if panicked {
                    tracing::error!("the accept thread panicked");
                }
                match held.release().map(Arc::try_unwrap) {
                    Some(Ok(listener)) => Some(listener_into_fd(listener)),
                    Some(Err(shared)) => {
                        keep_open(shared);
                        None
                    }
                    None => None,
                }
            }
            Joined::TimedOut => {
                tracing::error!("the accept thread did not stop; leaving it running");
                held.keep_open();
                None
            }
        }
    }
}

impl Drop for Listening {
    /// A router that never stopped listening (it panicked past its
    /// containment, or never started) still stops here.
    fn drop(&mut self) {
        self.stop();
    }
}

/// [`Listening::stop`]'s handle on the listener. Dropped without
/// [`release`](Self::release), which only a panic unwinding `stop` does (in
/// the shutdown call), it keeps the listener open ([`keep_open`]), as a
/// failed shutdown does: else the accept thread could hold the last handle
/// and remove a newer server's socket file when it ends.
struct KeptUnlessReleased(Option<Arc<Listener>>);

impl KeptUnlessReleased {
    /// The handle, for `stop` to drop.
    fn release(mut self) -> Option<Arc<Listener>> {
        self.0.take()
    }

    /// Keeps the listener open until the process exits.
    fn keep_open(self) {
        if let Some(l) = self.release() {
            keep_open(l);
        }
    }
}

impl Drop for KeptUnlessReleased {
    fn drop(&mut self) {
        if let Some(l) = self.0.take() {
            if thread::panicking() {
                tracing::error!("stopping the accept loop panicked; leaving it running");
            }
            keep_open(l);
        }
    }
}

/// Keeps `listener` open until the process exits. Its drop removes the
/// socket file by path, with no check that the file is still its own:
/// dropped later by an accept thread that outlived the stop, it could remove
/// a newer server's file. The stale file it leaves is replaced by the next
/// `listen_at`, which finds that nothing answers on it.
fn keep_open(listener: Arc<Listener>) {
    std::mem::forget(listener);
}

/// Accepts connections until the server is exiting and the listener is shut
/// down. Each connection is assigned the next window id.
fn accept_loop(
    listener: &Listener,
    router: &Sender<RouterMsg>,
    welcoming: &Arc<Welcoming>,
    epoch: Instant,
    budget: QueueBudget,
    latency: &Arc<KeyStamps>,
) {
    let _span = tracing::info_span!("accept").entered();
    let mut last_window = 0u64;
    loop {
        let conn = accept(listener);
        if welcoming.is_exiting() {
            break;
        }
        match conn {
            Ok(stream) => {
                last_window += 1;
                let window = WindowId::from(last_window);
                let router = router.clone();
                let latency = Arc::clone(latency);
                let welcoming = Arc::clone(welcoming);
                let spawned = thread::Builder::new()
                    .name(format!("jetty-hello-{last_window}"))
                    .spawn(move || {
                        handshake(window, stream, &router, &welcoming, epoch, budget, latency);
                    });
                if let Err(e) = spawned {
                    tracing::warn!(error = %e, "no handshake thread; connection dropped");
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "accept failed");
                thread::sleep(ACCEPT_BACKOFF);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use std::sync::atomic::AtomicBool;

    use crossbeam_channel::{RecvTimeoutError, TryRecvError};

    use super::*;

    #[test]
    fn no_welcome_once_closed_and_close_waits_for_one_being_written() {
        // A wait no test outlasts: `close` waits for the writer however
        // slowly it runs.
        let (welcoming, _welcomed) = Welcoming::new(Duration::from_secs(600), HANDSHAKE_TIMEOUT);
        let welcoming = Arc::new(welcoming);
        assert_eq!(welcoming.welcome(|| 1).map(|(r, _)| r), Some(1));

        // A `Welcome` being written when `close` starts.
        let written = Arc::new(AtomicBool::new(false));
        let (entered_tx, entered) = bounded(0);
        let (finish_tx, finish) = bounded::<()>(0);
        let writer = thread::spawn({
            let welcoming = Arc::clone(&welcoming);
            let written = Arc::clone(&written);
            move || {
                welcoming
                    .welcome(|| {
                        entered_tx.send(()).expect("entered");
                        let _ = finish.recv();
                        written.store(true, Ordering::SeqCst);
                    })
                    .map(|(r, _)| r)
            }
        });
        entered.recv().expect("the writer is in its Welcome");
        let closer = thread::spawn({
            let welcoming = Arc::clone(&welcoming);
            let written = Arc::clone(&written);
            move || {
                welcoming.close();
                written.load(Ordering::SeqCst)
            }
        });
        // `close` has begun; the writer is still held in its `Welcome`.
        let deadline = Instant::now() + Duration::from_secs(20);
        while !welcoming.is_exiting() {
            assert!(Instant::now() < deadline, "close never began");
            thread::yield_now();
        }
        finish_tx.send(()).expect("finish");
        assert!(
            closer.join().expect("close"),
            "close returned while a Welcome was being written"
        );
        assert_eq!(writer.join().expect("writer"), Some(()));

        assert!(welcoming.welcome(|| 3).is_none(), "welcomed after close");
        assert!(welcoming.is_exiting());
    }

    /// The welcomed receiver disconnects only once the server is exiting
    /// and every handshake welcomed before that is done.
    #[test]
    fn the_welcomed_receiver_waits_for_every_welcomed_handshake() {
        let (welcoming, welcomed) = Welcoming::new(Duration::from_secs(600), HANDSHAKE_TIMEOUT);
        let ((), held) = welcoming.welcome(|| ()).expect("welcomed");
        welcoming.close();
        assert!(
            matches!(welcomed.try_recv(), Err(TryRecvError::Empty)),
            "disconnected while a welcomed handshake was still going"
        );
        drop(held);
        assert!(matches!(
            welcomed.try_recv(),
            Err(TryRecvError::Disconnected)
        ));
    }

    /// Reports success without waking the accept thread: as one that did
    /// not end within its wait.
    #[allow(clippy::unnecessary_wraps)] // the `ShutdownListener` seam's signature
    fn wake_nothing(_listener: &Listener) -> io::Result<()> {
        Ok(())
    }

    fn panicking_shutdown(_listener: &Listener) -> io::Result<()> {
        panic!("injected: the shutdown call panicked")
    }

    fn refuse(_listener: &Listener) -> io::Result<()> {
        Err(io::Error::other(
            "injected: the listener cannot be shut down",
        ))
    }

    /// The accept thread could not be stopped (`shutdown` fails or panics,
    /// or the thread does not end within its wait): `stop` returns (or its
    /// panic goes on), a new server takes the path, and when the old thread
    /// ends at last it does not remove the new server's socket file.
    fn an_accept_thread_that_outlives_the_stop_leaves_a_new_servers_file(
        shutdown: ShutdownListener,
    ) {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("s.sock");
        let mut l = Listening::start(
            jetty_platform::listen_at(&path).expect("listen"),
            crossbeam_channel::unbounded().0,
            Instant::now(),
            QueueBudget::default(),
            Arc::new(KeyStamps::new(false)),
            shutdown,
            HANDSHAKE_TIMEOUT,
        )
        .expect("listening");
        // Not waited for: the thread is still blocked in `accept`.
        l.accept_wait = Duration::ZERO;
        // To wake the thread later, as a late connection or error could.
        let old = Arc::clone(l.listener.as_ref().expect("listening"));
        let (stopped_tx, stopped) = bounded(1);
        thread::spawn(move || {
            // A panicking shutdown's panic goes on; the test still reads `l`.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| l.stop()));
            let _ = stopped_tx.send(l);
        });
        let l = stopped
            .recv_timeout(Duration::from_secs(20))
            .expect("stop returned");

        // A new server finds the file stale and takes the path.
        std::fs::remove_file(&path).expect("remove the old file");
        let new = jetty_platform::listen_at(&path).expect("a new server listens");
        jetty_platform::shutdown_listener(&old).expect("wake the old accept thread");
        drop(old);
        assert!(
            matches!(
                l.ended.recv_timeout(Duration::from_secs(20)),
                Err(RecvTimeoutError::Disconnected)
            ),
            "the old accept thread ended"
        );

        assert!(
            path.exists(),
            "the old accept thread removed the new server's socket file"
        );
        let _c = jetty_platform::connect_at(&path).expect("connect to the new server");
        jetty_platform::accept(&new).expect("the new listener has the connection");
    }

    #[test]
    fn a_listener_that_cannot_be_shut_down_is_kept_open() {
        an_accept_thread_that_outlives_the_stop_leaves_a_new_servers_file(refuse);
    }

    #[test]
    fn a_shutdown_that_panics_keeps_the_listener_open() {
        an_accept_thread_that_outlives_the_stop_leaves_a_new_servers_file(panicking_shutdown);
    }

    #[test]
    fn an_accept_thread_that_does_not_stop_in_time_keeps_its_listener_open() {
        an_accept_thread_that_outlives_the_stop_leaves_a_new_servers_file(wake_nothing);
    }
}
