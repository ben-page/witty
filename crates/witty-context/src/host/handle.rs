//! The context host's handle: [`HostSpawner`] starts the host's thread, and [`ContextHost`] sends it requests and stops
//! it.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use tracing::{error, warn};
use witty_core::{
    ContextFolder, ContextKey, ContextProvider, ContextService, ContextSink, ContextSpawner,
    TerminalId, panic_message,
};

use witty_platform::probe::ProbeGuard;

use super::{Host, HostConfig, Msg};

/// The context host thread's name.
const THREAD_NAME: &str = "witty-context";

/// Ends the thread's completion signal when the thread body returns or unwinds.
pub(super) struct Finished(#[allow(dead_code)] pub(super) Sender<()>);

/// Starts the context host thread with its providers. The composition root builds one.
pub struct HostSpawner {
    providers: Vec<Box<dyn ContextProvider>>,
    cfg: HostConfig,
    /// The refusal state of the host's poll prober.
    guard: ProbeGuard,
}

impl HostSpawner {
    /// A spawner whose host runs `providers`, in this order, for every folder. Its poll prober refuses through a
    /// guard of its own, which reads no mount table.
    #[must_use]
    pub fn new(providers: Vec<Box<dyn ContextProvider>>, cfg: HostConfig) -> Self {
        Self {
            providers,
            cfg,
            guard: ProbeGuard::without_mounts(Arc::new(Instant::now)),
        }
    }

    /// This spawner, but its host's poll prober refuses through `guard`, which the git provider shares at the
    /// composition root (`GitConfig::with_probe_guard`): a path stuck in either is refused by both, and one cap
    /// counts the stuck calls of both.
    #[must_use]
    pub fn with_probe_guard(mut self, guard: ProbeGuard) -> Self {
        self.guard = guard;
        self
    }

    /// The host this spawner starts, sending its answers to `sink`.
    pub(super) fn into_host(self, sink: Arc<dyn ContextSink>) -> Host {
        let Self {
            providers,
            cfg,
            guard,
        } = self;
        Host::with_guard(providers, sink, cfg, guard)
    }
}

impl ContextSpawner for HostSpawner {
    /// Spawns the `witty-context` thread. If it cannot be spawned, logs a warning and returns a service that
    /// answers nothing.
    fn start(self: Box<Self>, sink: Arc<dyn ContextSink>) -> Box<dyn ContextService> {
        let (tx, rx) = unbounded();
        let (finished_tx, finished) = bounded::<()>(0);
        let stop_wait = self.cfg.stop_wait;
        let spawned = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                // Dropped after the host (and its providers) on return and on unwind.
                let _finished = Finished(finished_tx);
                run_guarded((*self).into_host(sink), &rx);
            });
        let thread = match spawned {
            Ok(handle) => Some((handle, finished)),
            Err(e) => {
                // The closure, and with it the receiver, is gone: every send fails and is ignored.
                warn!(error = %e, "context host thread did not start; terminals get no context");
                None
            }
        };
        Box::new(ContextHost {
            tx,
            thread,
            stop_wait,
        })
    }
}

/// Runs the host; a panic that still ends the thread is logged, since nothing else would say terminals have
/// lost their context updates.
pub(super) fn run_guarded(host: Host, rx: &Receiver<Msg>) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| host.run(rx))) {
        error!(
            panic = panic_message(&*payload),
            "context host thread panicked; terminals get no context until a restart"
        );
    }
}

/// The handle to the context host thread, returned boxed by [`HostSpawner`].
///
/// Every method sends and returns at once; a host that has stopped ignores them. Dropping it sends a stop and
/// waits at most [`HostConfig::stop_wait`] for the thread; one that has not ended by then is detached with a
/// warning and ends when its resolve returns. The `git` child is bounded by its own timeout; after `SIGKILL` its reap
/// waits up to 100 ms, then moves to a reaper thread, and with 16 of those waiting `git` is not started. The poll's
/// checks of watched files are bounded by [`HostConfig::probe_timeout`]: a stuck file is skipped and the other
/// terminals keep their updates. The git provider's filesystem calls and its spawns of `git` (the `PATH` search and the
/// exec) are bounded by `GitConfig::probe_timeout`; one that gives no answer makes the lookup `Err(retry)`, and the
/// host asks again. At the composition root the host's prober and the git provider's share one `ProbeGuard`
/// ([`HostSpawner::with_probe_guard`], `GitConfig::with_probe_guard`): a stuck call refuses its path in both
/// probers, and a stuck call on a canonical path (such as a watched file, a git dir or the shell's canonical folder)
/// its whole mount while it is stuck; a call on the folder as the shell reports it, which may go through a symlink, or
/// on the `git` program refuses only that path. Both refuse every call once 16 calls are stuck between them: change
/// detection and every resolve stop until a stuck call returns. A path whose stuck call returns is still refused for a
/// cool-down: 5 s, doubling while the path keeps timing out, up to 300 s; an answer in time ends it. That is one shared
/// cap: up to 16 abandoned probe threads and 16 reaper threads, plus the reap thread of each spawn that outlived its
/// probe and then returned a child (one per such spawn, not counted).
pub struct ContextHost {
    pub(super) tx: Sender<Msg>,
    /// The thread and the channel that disconnects when its body ends.
    pub(super) thread: Option<(JoinHandle<()>, Receiver<()>)>,
    pub(super) stop_wait: Duration,
}

impl ContextService for ContextHost {
    fn locate(&self, key: ContextKey, folder: ContextFolder) {
        let _ = self.tx.send(Msg::Locate(key, folder));
    }

    fn refresh(&self, terminal: TerminalId) {
        let _ = self.tx.send(Msg::Refresh(terminal));
    }

    fn forget(&self, terminal: TerminalId) {
        let _ = self.tx.send(Msg::Forget(terminal));
    }
}

impl Drop for ContextHost {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        let Some((handle, finished)) = self.thread.take() else {
            return;
        };
        // Nothing is ever sent: the channel disconnects when the thread's body returns or unwinds.
        if finished.recv_timeout(self.stop_wait) == Err(RecvTimeoutError::Timeout) {
            warn!(
                wait = ?self.stop_wait,
                "context host thread did not stop in time; detaching it"
            );
            return;
        }
        if let Err(payload) = handle.join() {
            error!(
                panic = panic_message(&*payload),
                "context host thread panicked"
            );
        }
    }
}
