//! Filesystem calls with a deadline: one dead network or FUSE folder must not
//! stall context for every terminal.
//!
//! A [`Prober`] runs each call on a kept worker thread and waits for it up to
//! its timeout. A call that outlives the timeout is abandoned: its worker
//! keeps the call (a thread stuck in the kernel cannot be stopped), joins the
//! stuck list with the call's path, and ends by itself if the call ever
//! returns. Until then a call on that path, or under it, is refused at once.
//! When the call returns the path cools down: still refused, for
//! [`COOL_DOWN_START`] the first time, doubling each time it stalls again up
//! to [`COOL_DOWN_MAX`], so a path that is slow but not dead costs one
//! deadline per cool-down, not one per call. A call on it, or under it, that
//! answers in time ends the cool-down. At [`MAX_STUCK_PROBES`] stuck workers
//! every call is refused, so a dead mount costs a bounded number of threads.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, bounded, unbounded};
use tracing::warn;

/// How long a filesystem call may take before it is abandoned.
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(1);
/// The most abandoned workers kept at once; past it every call is refused.
pub(crate) const MAX_STUCK_PROBES: usize = 16;
/// How long a path is refused after its first stuck call returns; it doubles
/// each time the path stalls again.
pub(crate) const COOL_DOWN_START: Duration = Duration::from_secs(5);
/// The longest cool-down.
pub(crate) const COOL_DOWN_MAX: Duration = Duration::from_secs(300);
/// The most cooling paths kept; at it, expired ones are dropped, then all.
pub(crate) const MAX_COOLING: usize = 256;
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
    /// Refused: a call on this path, which the probed path is or lies under,
    /// was slow, and its path is cooling down.
    #[error("refused: a filesystem call on {0} was slow; cooling down")]
    Cooling(String),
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
    /// The call, which sends its own result and gives the time it returned,
    /// on the prober's clock.
    work: Box<dyn FnOnce() -> Instant + Send>,
}

/// The kept worker: its job queue, and its end signal.
struct Worker {
    /// Closing it ends the worker once its current job returns.
    jobs: Sender<Job>,
    /// Gets the time its last call returned, then disconnects, when the
    /// worker's thread ends.
    ended: Receiver<Instant>,
}

/// An abandoned worker: the path of its stuck call, and its end signal.
struct Stuck {
    /// The path the stuck call touches.
    path: String,
    /// Gets the time the stuck call returned, then disconnects, when the
    /// worker's thread ends.
    ended: Receiver<Instant>,
    /// The time taken from `ended`, once it came.
    returned: Option<Instant>,
}

impl Stuck {
    /// When the stuck call returned, once its worker has ended; `now` for a
    /// worker that ended without saying (not expected).
    fn returned(&mut self, now: Instant) -> Option<Instant> {
        if self.returned.is_none() {
            match self.ended.try_recv() {
                Ok(at) => self.returned = Some(at),
                Err(TryRecvError::Disconnected) => self.returned = Some(now),
                Err(TryRecvError::Empty) => {}
            }
        }
        self.returned
    }
}

/// A path whose stuck call returned: refused until `until`.
struct Cooling {
    /// The path the stuck call touched.
    path: String,
    /// Refused before this.
    until: Instant,
    /// The cool-down that set `until`; the next stall doubles it.
    delay: Duration,
}

/// Runs filesystem calls on a kept worker with a deadline, abandons and
/// refuses stuck paths, and keeps at most [`MAX_STUCK_PROBES`] abandoned
/// workers. A path whose stuck call returns cools down (see the module).
/// Owned by one thread; [`run`](Self::run) blocks it for at most the
/// timeout. Dropping it never waits: an idle worker ends when its queue
/// closes, and a stuck one when its call returns.
pub(crate) struct Prober {
    /// How long [`run`](Self::run) waits for a call.
    timeout: Duration,
    /// Started on the first call, on the caller's thread, so it inherits
    /// that thread's priority (on Linux, its nice value).
    worker: Option<Worker>,
    /// The clock for cool-downs.
    now: Arc<dyn Fn() -> Instant + Send + Sync>,
    /// The paths cooling down, or expired and waiting for an answer in time.
    cooling: Vec<Cooling>,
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
        Self::with_clock(timeout, Arc::new(Instant::now))
    }

    /// A prober that waits up to `timeout` and takes cool-down times from
    /// `now`.
    pub(crate) fn with_clock(
        timeout: Duration,
        now: Arc<dyn Fn() -> Instant + Send + Sync>,
    ) -> Self {
        Self {
            timeout: timeout.clamp(MIN_TIMEOUT, MAX_TIMEOUT),
            worker: None,
            now,
            cooling: Vec::new(),
            stuck: Vec::new(),
            told_full: false,
            gates: Vec::new(),
        }
    }

    /// Runs `f`, which touches the filesystem at `path`, on the worker, and
    /// waits up to the timeout for its value. Refused at once when `path` is
    /// (or is under) a stuck call's path or a cooling one, or when the most
    /// workers are stuck. An answer in time ends the cool-down of every
    /// cooling path that `path` is or lies under.
    pub(crate) fn run<T: Send + 'static>(
        &mut self,
        path: &str,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ProbeError> {
        let now = (self.now)();
        self.reap(now);
        if let Some(s) = self.stuck.iter().find(|s| is_under(path, &s.path)) {
            return Err(ProbeError::Blocked(s.path.clone()));
        }
        if let Some(c) = self
            .cooling
            .iter()
            .find(|c| now < c.until && is_under(path, &c.path))
        {
            return Err(ProbeError::Cooling(c.path.clone()));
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
        let clock = Arc::clone(&self.now);
        let work = Box::new(move || {
            let out = catch_unwind(AssertUnwindSafe(f))
                .map_err(|p| ProbeError::Panicked(jetty_core::panic_message(&*p).to_owned()));
            let returned = clock();
            // The caller may have given up on this call; then nobody reads it.
            let _ = tx.send(out);
            returned
        });
        if self.worker()?.jobs.send(Job { gates, work }).is_err() {
            self.worker = None;
            return Err(worker_ended());
        }
        match rx.recv_timeout(self.timeout) {
            Ok(out) => {
                self.cooling.retain(|c| !is_under(path, &c.path));
                out
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some(w) = self.worker.take() {
                    // Dropping `w.jobs` here lets the worker end once the call returns.
                    self.stuck.push(Stuck {
                        path: path.to_owned(),
                        ended: w.ended,
                        returned: None,
                    });
                }
                warn!(
                    path,
                    timeout = ?self.timeout,
                    "a filesystem call did not return in time; calls on this path are refused until it does, then for a cool-down"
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
    ///
    /// It must start here, on the first call, and not when the prober is
    /// built: the `git` child inherits the nice value of the thread that
    /// starts this worker, which is the context host's thread only after the
    /// host has lowered its priority.
    fn worker(&mut self) -> Result<&Worker, ProbeError> {
        let w = match self.worker.take() {
            Some(w) if !has_ended(&w.ended) => w,
            _ => spawn_worker()?,
        };
        Ok(self.worker.insert(w))
    }

    /// Drops the stuck workers that have ended; their paths cool down from
    /// when their calls returned. `now` is the prober's clock.
    fn reap(&mut self, now: Instant) {
        let mut ended = Vec::new();
        self.stuck.retain_mut(|s| match s.returned(now) {
            Some(at) => {
                ended.push((std::mem::take(&mut s.path), at));
                false
            }
            None => true,
        });
        for (path, returned) in ended {
            self.start_cooling(path, returned, now);
        }
        if self.stuck.len() < MAX_STUCK_PROBES {
            self.told_full = false;
        }
    }

    /// Starts `path`'s cool-down at `returned`, when its stuck call returned:
    /// [`COOL_DOWN_START`], or twice its last one (at most [`COOL_DOWN_MAX`])
    /// when it is already kept. `now` is the prober's clock.
    fn start_cooling(&mut self, path: String, returned: Instant, now: Instant) {
        let same = |c: &Cooling| c.path.trim_end_matches('/') == path.trim_end_matches('/');
        if let Some(c) = self.cooling.iter_mut().find(|c| same(c)) {
            c.delay = c.delay.saturating_mul(2).min(COOL_DOWN_MAX);
            c.until = returned.checked_add(c.delay).unwrap_or(returned);
            return;
        }
        if self.cooling.len() >= MAX_COOLING {
            self.cooling.retain(|c| now < c.until);
            if self.cooling.len() >= MAX_COOLING {
                self.cooling.clear();
            }
        }
        self.cooling.push(Cooling {
            path,
            until: returned.checked_add(COOL_DOWN_START).unwrap_or(returned),
            delay: COOL_DOWN_START,
        });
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
        self.await_returns(within);
        let now = (self.now)();
        self.reap(now);
        self.stuck.is_empty()
    }

    /// Waits up to `within` for the stuck workers to end, without noticing
    /// them as [`run`](Self::run) does, so a test can move the clock between
    /// a stuck call's return and the prober's next call.
    #[cfg(test)]
    pub(crate) fn await_returns(&mut self, within: Duration) {
        let deadline = Instant::now() + within;
        for s in self.stuck.iter_mut().filter(|s| s.returned.is_none()) {
            // Gets the return time as the worker ends, or nothing when time is up.
            if let Ok(at) = s.ended.recv_deadline(deadline) {
                s.returned = Some(at);
            }
        }
    }

    /// Changes the timeout (not clamped), so a test can stall fast and then
    /// give a healthy probe room.
    #[cfg(test)]
    pub(crate) fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// Moves the clock forward by `by`, so a test can pass a cool-down
    /// without waiting.
    #[cfg(test)]
    pub(crate) fn advance_clock(&mut self, by: Duration) {
        let before = Arc::clone(&self.now);
        self.now = Arc::new(move || before() + by);
    }

    /// How many paths are kept cooling.
    #[cfg(test)]
    pub(crate) fn cooling(&self) -> usize {
        self.cooling.len()
    }

    /// How many workers are stuck.
    #[cfg(test)]
    pub(crate) fn stuck(&self) -> usize {
        self.stuck.len()
    }
}

/// Whether the kept worker behind `ended` has ended (or is ending).
fn has_ended(ended: &Receiver<Instant>) -> bool {
    !matches!(ended.try_recv(), Err(TryRecvError::Empty))
}

/// Starts a worker thread that runs jobs until its queue closes.
fn spawn_worker() -> Result<Worker, ProbeError> {
    let (jobs, queue) = unbounded::<Job>();
    let (end, ended) = bounded::<Instant>(1);
    thread::Builder::new()
        .name(WORKER_NAME.to_owned())
        .spawn(move || {
            let mut returned = None;
            for job in queue {
                for gate in &job.gates {
                    // A gate never sends; its sender's drop opens it.
                    let _ = gate.recv();
                }
                returned = Some((job.work)());
            }
            // The end signal: the last call's return time, then the drop.
            if let Some(at) = returned {
                let _ = end.try_send(at);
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
