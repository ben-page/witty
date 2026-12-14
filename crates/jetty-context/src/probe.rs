//! Filesystem calls with a deadline: one dead network or FUSE folder must not
//! stall context for every terminal.
//!
//! A [`Prober`] runs each call on a kept worker thread and waits for it up to
//! its timeout. A call that outlives the timeout is abandoned: its worker
//! keeps the call (a thread stuck in the kernel cannot be stopped), joins the
//! stuck list with the call's path, and ends by itself if the call ever
//! returns. Until then a call on that path, or under it, is refused at once,
//! and at [`MAX_STUCK_PROBES`] stuck workers every call is refused, so a dead
//! mount costs a bounded number of threads.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, bounded, unbounded};
use tracing::warn;

/// How long a filesystem call may take before it is abandoned.
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(1);
/// The most abandoned workers kept at once; past it every call is refused.
pub(crate) const MAX_STUCK_PROBES: usize = 16;
/// The shortest timeout a [`Prober`] takes.
const MIN_TIMEOUT: Duration = Duration::from_millis(1);
/// The longest timeout a [`Prober`] takes.
const MAX_TIMEOUT: Duration = Duration::from_hours(24);
/// The kept worker's thread name.
const WORKER_NAME: &str = "jetty-ctx-probe";

/// Why a probe gave no value.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ProbeError {
    /// The call outlived the timeout; its worker was abandoned.
    #[error("the filesystem call did not return within {0:?}")]
    TimedOut(Duration),
    /// Refused: a call on this path, which the probed path is or lies under,
    /// is still stuck.
    #[error("refused: a filesystem call on {0} is still stuck")]
    Blocked(String),
    /// Refused: this many workers are stuck, the most kept.
    #[error("refused: {0} filesystem calls are stuck")]
    Full(usize),
    /// The worker thread could not be started.
    #[error("starting the probe worker: {0}")]
    Spawn(#[source] std::io::Error),
    /// The call panicked, with this message; the worker lives on.
    #[error("the filesystem call panicked: {0}")]
    Panicked(String),
}

/// One call for the worker.
struct Job {
    /// Test stalls: the worker waits for each to close before it runs
    /// `work`. Always empty outside tests.
    gates: Vec<Receiver<()>>,
    /// The call, which sends its own result.
    work: Box<dyn FnOnce() + Send>,
}

/// The kept worker: its job queue, and its end signal.
struct Worker {
    /// Closing it ends the worker once its current job returns.
    jobs: Sender<Job>,
    /// Disconnects when the worker's thread ends.
    ended: Receiver<()>,
}

/// An abandoned worker: the path of its stuck call, and its end signal.
struct Stuck {
    /// The path the stuck call touches.
    path: String,
    /// Disconnects when the worker's thread ends.
    ended: Receiver<()>,
}

/// Runs filesystem calls on a kept worker with a deadline, abandons and
/// refuses stuck paths, and keeps at most [`MAX_STUCK_PROBES`] abandoned
/// workers. Owned by one thread; [`run`](Self::run) blocks it for at most
/// the timeout. Dropping it never waits: an idle worker ends when its queue
/// closes, and a stuck one when its call returns.
pub(crate) struct Prober {
    /// How long [`run`](Self::run) waits for a call.
    timeout: Duration,
    /// Started on the first call, on the caller's thread, so it inherits
    /// that thread's priority (on Linux, its nice value).
    worker: Option<Worker>,
    /// The abandoned workers, at most [`MAX_STUCK_PROBES`].
    stuck: Vec<Stuck>,
    /// The cap's warning has been logged since the prober last fell below it.
    told_full: bool,
    /// Test stalls by path prefix; empty outside tests.
    gates: Vec<(String, Receiver<()>)>,
}

impl Prober {
    /// A prober that waits up to `timeout`, clamped to 1 ms ..= 1 day.
    pub(crate) fn new(timeout: Duration) -> Self {
        Self {
            timeout: timeout.clamp(MIN_TIMEOUT, MAX_TIMEOUT),
            worker: None,
            stuck: Vec::new(),
            told_full: false,
            gates: Vec::new(),
        }
    }

    /// Runs `f`, which touches the filesystem at `path`, on the worker, and
    /// waits up to the timeout for its value. Refused at once when `path` is
    /// (or is under) a stuck call's path, or when the most workers are stuck.
    pub(crate) fn run<T: Send + 'static>(
        &mut self,
        path: &str,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ProbeError> {
        self.reap();
        if let Some(s) = self.stuck.iter().find(|s| is_under(path, &s.path)) {
            return Err(ProbeError::Blocked(s.path.clone()));
        }
        if self.stuck.len() >= MAX_STUCK_PROBES {
            if !self.told_full {
                self.told_full = true;
                warn!(
                    stuck = self.stuck.len(),
                    "filesystem calls are stuck; context lookups are refused until one returns"
                );
            }
            return Err(ProbeError::Full(self.stuck.len()));
        }
        let (tx, rx) = bounded(1);
        let gates = self
            .gates
            .iter()
            .filter(|(prefix, _)| is_under(path, prefix))
            .map(|(_, gate)| gate.clone())
            .collect();
        let work = Box::new(move || {
            let out = catch_unwind(AssertUnwindSafe(f))
                .map_err(|p| ProbeError::Panicked(jetty_core::panic_message(&*p).to_owned()));
            // The caller may have given up on this call; then nobody reads it.
            let _ = tx.send(out);
        });
        if self.worker()?.jobs.send(Job { gates, work }).is_err() {
            self.worker = None;
            return Err(worker_ended());
        }
        match rx.recv_timeout(self.timeout) {
            Ok(out) => out,
            Err(RecvTimeoutError::Timeout) => {
                if let Some(w) = self.worker.take() {
                    // Dropping `w.jobs` here lets the worker end once the call returns.
                    self.stuck.push(Stuck {
                        path: path.to_owned(),
                        ended: w.ended,
                    });
                }
                warn!(
                    path,
                    timeout = ?self.timeout,
                    "a filesystem call did not return in time; calls on this path are refused until it does"
                );
                Err(ProbeError::TimedOut(self.timeout))
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.worker = None;
                Err(worker_ended())
            }
        }
    }

    /// The kept worker, started when there is none or it has ended.
    fn worker(&mut self) -> Result<&Worker, ProbeError> {
        let w = match self.worker.take() {
            Some(w) if !has_ended(&w.ended) => w,
            _ => spawn_worker()?,
        };
        Ok(self.worker.insert(w))
    }

    /// Drops the stuck workers that have ended.
    fn reap(&mut self) {
        self.stuck.retain(|s| !has_ended(&s.ended));
        if self.stuck.len() < MAX_STUCK_PROBES {
            self.told_full = false;
        }
    }

    /// Stalls every later call at or under `prefix`, on the worker before it
    /// runs, until the returned sender is dropped.
    #[cfg(test)]
    pub(crate) fn stall_under(&mut self, prefix: &str) -> Sender<()> {
        let (tx, rx) = bounded(0);
        self.gates.push((prefix.to_owned(), rx));
        tx
    }

    /// Waits up to `within` for the stuck workers to end, drops the ended
    /// ones, and is true when none are left.
    #[cfg(test)]
    pub(crate) fn settle(&mut self, within: Duration) -> bool {
        let deadline = std::time::Instant::now() + within;
        self.stuck.retain(|s| {
            !matches!(
                s.ended.recv_deadline(deadline),
                Err(RecvTimeoutError::Disconnected)
            )
        });
        self.reap();
        self.stuck.is_empty()
    }

    /// Changes the timeout (not clamped), so a test can stall fast and then
    /// give a healthy probe room.
    #[cfg(test)]
    pub(crate) fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// How many workers are stuck.
    #[cfg(test)]
    pub(crate) fn stuck(&self) -> usize {
        self.stuck.len()
    }
}

/// Whether the worker behind `ended` has ended.
fn has_ended(ended: &Receiver<()>) -> bool {
    matches!(ended.try_recv(), Err(TryRecvError::Disconnected))
}

/// Starts a worker thread that runs jobs until its queue closes.
fn spawn_worker() -> Result<Worker, ProbeError> {
    let (jobs, queue) = unbounded::<Job>();
    let (alive, ended) = bounded::<()>(0);
    thread::Builder::new()
        .name(WORKER_NAME.to_owned())
        .spawn(move || {
            // Held for the thread's life: its drop is the end signal.
            let _alive = alive;
            for job in queue {
                for gate in &job.gates {
                    // A gate never sends; its sender's drop opens it.
                    let _ = gate.recv();
                }
                (job.work)();
            }
        })
        .map_err(ProbeError::Spawn)?;
    Ok(Worker { jobs, ended })
}

/// The error for a worker that ended without an answer. Not expected: a
/// call's panic is caught on the worker.
fn worker_ended() -> ProbeError {
    ProbeError::Panicked("the probe worker ended without an answer".to_owned())
}

/// Whether `path` is `prefix` or lies under it: `prefix` followed by `/`
/// (`/mnt/ab` is not under `/mnt/a`). A trailing `/` on either is ignored.
fn is_under(path: &str, prefix: &str) -> bool {
    let (path, prefix) = (path.trim_end_matches('/'), prefix.trim_end_matches('/'));
    path.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests;
