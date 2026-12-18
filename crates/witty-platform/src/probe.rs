//! Filesystem calls with a deadline: one dead network or FUSE folder must not stall the thread that asks, nor, through
//! it, every terminal or window that thread serves.
//!
//! A [`Prober`] runs each call on a kept worker thread and waits for it up to its timeout. A call that outlives the
//! timeout is abandoned: its worker keeps the call (a thread stuck in the kernel cannot be stopped), joins the stuck
//! list with the call's path, and ends by itself if the call ever returns. Until then a call on that path, or under
//! it, is refused at once, and so is a call on the same mount: when the stuck path is canonical (the caller says so,
//! [`PathKind::Canonical`]) and its guard has a mount table, the stuck call takes as its mount the longest mount
//! point its path lies under, and a call whose own longest mount point equals it is refused (equal, never under: a
//! call stuck on `/` leaves `/home` alone when it is its own mount). A dead mount then costs one deadline, not one
//! per path on it. When the call returns the mount lives again, and only the path cools down: still refused, for
//! [`COOL_DOWN_START`] the first time, doubling each time it stalls again up to [`COOL_DOWN_MAX`], so a path that is
//! slow but not dead costs one deadline per cool-down, not one per call. A call on it, or under it, that answers in
//! time ends the cool-down. At the guard's cap of stuck workers ([`MAX_STUCK_PROBES`], or the caller's own,
//! [`ProbeGuard::with_max_stuck`]) every call is refused, so a dead mount costs a bounded number of threads.
//!
//! Only a canonical path (absolute, symlinks resolved) takes a mount: a mount is found by comparing strings, and a path
//! through a symlink names the mount of the link, not of the folder its call hangs in. A shell reports its folder
//! logically (`$PWD`, symlinks kept), so with `~/nfs` linked to `/mnt/nfs`, a call stuck on `~/nfs/proj` would refuse
//! `/home` (or `/`) and every healthy terminal on it, for as long as the call stays stuck. A caller that also knows the
//! canonical path (the OS gives it for a process's folder) can make a call on that one first, which then meets the
//! stall and takes the mount. A path as the caller got it ([`PathKind::AsGiven`], the default of [`Prober::run`])
//! refuses only itself and what lies under it. The refusal side compares strings for every call: any path under a dead
//! mount's point is refused.
//!
//! A caller that has only a path as given, but wants the mount rule, resolves it inside the call, one name at a time
//! ([`Prober::run_walk`]). Before it touches anything it names the canonical path it is about to touch (the folder
//! resolved so far plus the next name) with [`Walk::step`]. So when the call hangs, the last path named is the one it
//! hangs on, and a timeout takes it as a canonical path: with `~/nfs` linked to a dead `/mnt/nfs`, a walk on
//! `~/nfs/proj` refuses the mount `/mnt/nfs`, and `/home` goes on. A walk that named nothing yet refuses only the path
//! it was asked for. A step is refused like a call, so a second walk through the link ends at its step onto the dead
//! mount and takes no thread; it is never refused for the cap (its thread runs already), nor for what the walk itself
//! is stuck on. A walk that was abandoned and gets moving again takes its refusals along: each step moves its entry to
//! the new path, and the mount it left is free. The entry takes the new path's mount only if the table read after the
//! walk's own timeout answered; a walk with no such read (it failed, or the walk had named nothing yet) refuses only
//! its path. When it returns, the last path it named cools down.
//!
//! The mount table is read right after a canonical path's timeout (the last path a walk named included), through the
//! prober itself, under the key `MOUNT_TABLE_KEY` with the same deadline: the read of `/proc/self/mountinfo` stalls in
//! exactly this case (a hung `umount` holds the mount namespace's lock), so read directly it could hang the caller's
//! thread. A table read that stalls costs one more deadline, once; while it is stuck or cooling, the read is refused
//! at once and stuck calls refuse only their paths. A read that gives no table (an error, a refusal, a timeout)
//! leaves the stuck call with no mount, though an older table is there: a mount made since would look like a part of
//! the healthy one above it. The read counts against the cap, so the call that fills the guard never learns its mount.
//!
//! The prober runs the call (the worker, the deadline, the test gates); its [`ProbeGuard`] keeps the stuck list,
//! the cool-downs, the cap and the last mount table, and decides the refusals. Probers built on one guard share
//! them: a path or mount stuck in one is refused in all, and the cap counts the stuck workers of all.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, bounded, unbounded};
use tracing::{debug, warn};

pub use guard::{Clock, ProbeGuard};
pub use walk::Walk;

mod guard;
#[cfg(any(test, feature = "testing"))]
mod hooks;
mod walk;

/// How long a filesystem call may take before it is abandoned.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(1);
/// The most abandoned workers kept at once, unless the guard has its own cap ([`ProbeGuard::with_max_stuck`]); at it
/// every call is refused.
pub const MAX_STUCK_PROBES: usize = 16;
/// How long a path is refused after its first stuck call returns; it doubles
/// each time the path stalls again.
pub const COOL_DOWN_START: Duration = Duration::from_secs(5);
/// The longest cool-down.
pub const COOL_DOWN_MAX: Duration = Duration::from_secs(300);
/// The most cooling paths kept; at it, expired ones are dropped, then all.
pub(crate) const MAX_COOLING: usize = 256;
/// The key the mount table is read under: relative, so it has no mount, and its own timeout never reads the table.
pub(crate) const MOUNT_TABLE_KEY: &str = "<mount table>";
/// The shortest timeout a [`Prober`] takes.
const MIN_TIMEOUT: Duration = Duration::from_millis(1);
/// The longest timeout a [`Prober`] takes.
const MAX_TIMEOUT: Duration = Duration::from_hours(24);
/// The most bytes of a worker's thread name: Linux cuts a longer one.
const MAX_NAME: usize = 15;
/// The worker's thread name until [`Prober::named`] gives another.
const DEFAULT_NAME: &str = "witty-probe";

/// What a probed path says about its mount: whether its stuck call may refuse the whole mount (see the module).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathKind {
    /// As the caller got it, perhaps through a symlink (the folder a shell reports, the `git` program): a stuck call
    /// refuses only this path and what lies under it, and reads no mount table.
    AsGiven,
    /// Canonical: absolute with every symlink resolved, so its string names the mount its call runs in (a process's
    /// folder as the OS gives it, a git dir `git rev-parse --path-format=absolute` printed, a file under one). A stuck
    /// call also refuses that mount.
    Canonical,
}

/// Why a probe gave no value.
#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    /// The call outlived the timeout; its worker was abandoned.
    #[error("the filesystem call did not return within {0:?}")]
    TimedOut(Duration),
    /// Refused: a filesystem call is still stuck on this path, which the probed path is or lies under (the path
    /// rule).
    #[error("refused: a filesystem call on {0} is still stuck")]
    Blocked(String),
    /// Refused: a filesystem call on the mount at this point, which is also the probed path's mount, is still stuck
    /// (the mount rule).
    #[error("refused: a filesystem call on the mount at {0} is still stuck")]
    MountBlocked(String),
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

/// Runs filesystem calls on a kept worker with a deadline, and abandons the stuck ones; its [`ProbeGuard`] refuses
/// stuck paths, the mounts of stuck canonical paths and cooling paths, and caps the abandoned workers (see the
/// module). Owned by one thread; [`run`](Self::run) blocks it for at most the timeout, and
/// [`run_canonical`](Self::run_canonical) and [`run_walk`](Self::run_walk) for twice it when their timeout reads the
/// mount table. Dropping it never waits: an idle worker ends when its queue closes, and a stuck one when its call
/// returns.
pub struct Prober {
    /// The worker's thread name.
    name: &'static str,
    /// How long [`run`](Self::run) waits for a call.
    timeout: Duration,
    /// Started on the first call, on the caller's thread, so it inherits
    /// that thread's priority (on Linux, its nice value).
    worker: Option<Worker>,
    /// The refusal state: the stuck calls, the cooling paths, the cap and the
    /// clock.
    guard: ProbeGuard,
    /// Test stalls by path prefix; empty outside tests.
    gates: Vec<(String, Receiver<()>)>,
}

impl Prober {
    /// A prober that waits up to `timeout`, clamped to 1 ms ..= 1 day, on its own guard: it refuses by path only.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn new(timeout: Duration) -> Self {
        Self::with_clock(timeout, Arc::new(Instant::now))
    }

    /// A prober that waits up to `timeout`, clamped to 1 ms ..= 1 day, on its own guard, which refuses by path only
    /// and takes cool-down times from `now`.
    #[must_use]
    pub fn with_clock(timeout: Duration, now: Arc<dyn Fn() -> Instant + Send + Sync>) -> Self {
        Self::with_guard(timeout, ProbeGuard::without_mounts(now))
    }

    /// A prober that waits up to `timeout`, clamped to 1 ms ..= 1 day, and
    /// refuses through `guard`, which other probers may share: a call stuck
    /// in one is refused in all, and the cap counts them all. Cool-downs and
    /// return times are taken on the guard's clock.
    #[must_use]
    pub fn with_guard(timeout: Duration, guard: ProbeGuard) -> Self {
        Self {
            name: DEFAULT_NAME,
            timeout: timeout.clamp(MIN_TIMEOUT, MAX_TIMEOUT),
            worker: None,
            guard,
            gates: Vec::new(),
        }
    }

    /// This prober, with its worker's thread named `name`, which shows in a debugger and in `top`. At most 15 bytes:
    /// Linux cuts a longer name. The default is `witty-probe`.
    ///
    /// # Panics
    ///
    /// In a debug build, when `name` is longer than 15 bytes.
    #[must_use]
    pub fn named(mut self, name: &'static str) -> Self {
        debug_assert!(name.len() <= MAX_NAME, "a thread name is at most 15 bytes");
        self.name = name;
        self
    }

    /// Runs `f`, which touches the filesystem at `path`, on the worker, and waits up to the timeout for its value;
    /// `path` is as the caller got it ([`PathKind::AsGiven`]), so a timeout refuses only `path` and what lies under
    /// it, and this call waits at most one timeout. Refused at once when `path` is (or is under) a stuck call's path
    /// or a cooling one, when it lies on a stuck canonical call's mount, or when the most workers are stuck. An
    /// answer in time ends the cool-down of every cooling path that `path` is or lies under.
    ///
    /// # Errors
    ///
    /// A [`ProbeError`]: the timeout, a refusal, or a call that panicked.
    pub fn run<T: Send + 'static>(
        &mut self,
        path: &str,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ProbeError> {
        self.run_as(path, PathKind::AsGiven, f)
    }

    /// [`run`](Self::run) on a canonical `path` ([`PathKind::Canonical`]): pass only a path known to have every
    /// symlink resolved. A timeout then reads the guard's mount table, if it has one, through
    /// [`run`](Self::run) (see the module), and the stuck call refuses its whole mount; so this call can wait up to
    /// two timeouts.
    ///
    /// # Errors
    ///
    /// As [`run`](Self::run).
    pub fn run_canonical<T: Send + 'static>(
        &mut self,
        path: &str,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ProbeError> {
        self.run_as(path, PathKind::Canonical, f)
    }

    /// [`run`](Self::run) or [`run_canonical`](Self::run_canonical), as `kind` says.
    ///
    /// # Errors
    ///
    /// As [`run`](Self::run).
    pub fn run_as<T: Send + 'static>(
        &mut self,
        path: &str,
        kind: PathKind,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ProbeError> {
        self.call(path, kind, None, move |_| f())
    }

    /// [`run`](Self::run) for a call that resolves `path` itself and goes where it leads: `f` names each canonical path
    /// with [`Walk::step`] before it touches it, and returns the step's refusal, if any, as its own. A timeout then
    /// takes the last path named as a canonical one, as [`run_canonical`](Self::run_canonical) takes its path (so this
    /// call too can wait up to two timeouts); with none named it takes `path`, as [`run`](Self::run) does. An answer in
    /// time ends the cool-down of every cooling path that `path` or the last path named is or lies under.
    ///
    /// # Errors
    ///
    /// As [`run`](Self::run), and whatever error `f` gives.
    pub fn run_walk<T: Send + 'static>(
        &mut self,
        path: &str,
        f: impl FnOnce(&Walk) -> Result<T, ProbeError> + Send + 'static,
    ) -> Result<T, ProbeError> {
        self.call(path, PathKind::AsGiven, None, f)?
    }

    /// Like [`Self::run_walk`] with an overall deadline including any mount table read.
    ///
    /// # Errors
    /// As [`Self::run_walk`]. An elapsed deadline refuses the call before starting.
    pub fn run_walk_until<T: Send + 'static>(
        &mut self,
        path: &str,
        deadline: Instant,
        f: impl FnOnce(&Walk) -> Result<T, ProbeError> + Send + 'static,
    ) -> Result<T, ProbeError> {
        self.call(path, PathKind::AsGiven, Some(deadline), f)?
    }

    /// Like [`Self::run_canonical`] with an overall deadline including any mount table read.
    ///
    /// # Errors
    /// As [`Self::run_canonical`]. An elapsed deadline refuses the call before starting.
    pub fn run_canonical_until<T: Send + 'static>(
        &mut self,
        path: &str,
        deadline: Instant,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ProbeError> {
        self.call(path, PathKind::Canonical, Some(deadline), move |_| f())
    }

    /// Runs `f` on the worker, with the walk it may name its steps on, and waits up to the timeout for its value.
    /// `kind` is of `path`, which counts on a timeout when `f` named no step.
    fn call<T: Send + 'static>(
        &mut self,
        path: &str,
        kind: PathKind,
        deadline: Option<Instant>,
        f: impl FnOnce(&Walk) -> T + Send + 'static,
    ) -> Result<T, ProbeError> {
        if deadline.is_some_and(|end| Instant::now() >= end) {
            return Err(ProbeError::TimedOut(Duration::ZERO));
        }
        let (clock, reservation) = self.guard.admit(path)?;
        let (tx, rx) = bounded(1);
        let gates = self
            .gates
            .iter()
            .filter(|(prefix, _)| is_under(path, prefix))
            .map(|(_, gate)| gate.clone())
            .collect();
        let guard = self.guard.clone();
        let worker = self.worker()?;
        let ended = worker.ended.clone();
        let walk = Walk::new(guard, ended.clone());
        let work = Box::new(move || {
            let out = catch_unwind(AssertUnwindSafe(|| f(&walk)))
                .map_err(|p| ProbeError::Panicked(witty_core::panic_message(&*p).to_owned()));
            let returned = clock();
            // The caller may have given up on this call; then nobody reads it.
            let _ = tx.send(out);
            returned
        });
        if worker.jobs.send(Job { gates, work }).is_err() {
            self.worker = None;
            return Err(worker_ended());
        }
        let timeout = deadline.map_or(self.timeout, |end| {
            self.timeout
                .min(end.saturating_duration_since(Instant::now()))
        });
        match rx.recv_timeout(timeout) {
            Ok(out) => {
                self.guard.answered(path, &ended);
                if deadline.is_some_and(|end| Instant::now() >= end) {
                    return Err(ProbeError::TimedOut(timeout));
                }
                out
            }
            Err(RecvTimeoutError::Timeout) => {
                let (at, kind) = self.guard.abandoned(path, kind, ended.clone(), reservation);
                // Dropping its queue lets the worker end once the call returns.
                self.worker = None;
                let mount = if kind == PathKind::Canonical && is_absolute(&at) {
                    self.read_mounts(&ended, deadline)
                } else {
                    None
                };
                if let Some(mount) = mount {
                    warn!(
                        path,
                        at,
                        mount,
                        ?timeout,
                        "a filesystem call timed out; its mount is refused until it returns, then where it stands cools down"
                    );
                } else {
                    warn!(
                        path,
                        at,
                        ?timeout,
                        "a filesystem call timed out; where it stands is refused until it returns, then cools down"
                    );
                }
                Err(ProbeError::TimedOut(timeout))
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.guard.lost(&ended);
                self.worker = None;
                Err(worker_ended())
            }
        }
    }

    /// Reads the guard's mount table through [`run`](Self::run) under [`MOUNT_TABLE_KEY`], on a fresh worker with the
    /// same deadline and refusals, after the canonical call whose worker signals on `ended` timed out. A table gives
    /// that call its mount, which this gives; anything else leaves it with none. The key is relative, so this read's
    /// own timeout reads nothing.
    fn read_mounts(
        &mut self,
        ended: &Receiver<Instant>,
        deadline: Option<Instant>,
    ) -> Option<String> {
        let table = self.guard.table()?;
        match self.call(MOUNT_TABLE_KEY, PathKind::AsGiven, deadline, move |_| {
            table.mount_points()
        }) {
            Ok(Ok(points)) => return self.guard.mounts_read(ended, points),
            Ok(Err(e)) => {
                warn!(error = %e, "the mount table could not be read; the stuck call refuses only its path");
            }
            Err(e @ ProbeError::Panicked(_)) => {
                warn!(error = %e, "reading the mount table panicked; the stuck call refuses only its path");
            }
            Err(e) => {
                debug!(error = %e, "the mount table was not read; the stuck call refuses only its path");
            }
        }
        None
    }

    /// The kept worker, started when there is none or it has ended.
    ///
    /// It must start here, on the first call, and not when the prober is
    /// built: the worker inherits the priority of the thread that starts it, and a spawned child inherits it
    /// in turn (the context host lowers its thread's priority before its first call, so the `git` child runs at
    /// the lowered one).
    fn worker(&mut self) -> Result<&Worker, ProbeError> {
        let w = match self.worker.take() {
            Some(w) if !has_ended(&w.ended) => w,
            _ => spawn_worker(self.name)?,
        };
        Ok(self.worker.insert(w))
    }
}

/// Whether the kept worker behind `ended` has ended (or is ending).
fn has_ended(ended: &Receiver<Instant>) -> bool {
    !matches!(ended.try_recv(), Err(TryRecvError::Empty))
}

/// Starts a worker thread that runs jobs until its queue closes.
fn spawn_worker(name: &'static str) -> Result<Worker, ProbeError> {
    let (jobs, queue) = unbounded::<Job>();
    let (end, ended) = bounded::<Instant>(1);
    thread::Builder::new()
        .name(name.to_owned())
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

/// Whether `path` is absolute: only an absolute path has a mount, so only a canonical one's timeout reads the mount
/// table.
fn is_absolute(path: &str) -> bool {
    path.starts_with('/')
}

/// Whether `path` is `prefix` or lies under it: `prefix` followed by `/`
/// (`/mnt/ab` is not under `/mnt/a`). A trailing `/` on either is ignored.
fn is_under(path: &str, prefix: &str) -> bool {
    let (path, prefix) = (path.trim_end_matches('/'), prefix.trim_end_matches('/'));
    path.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod concurrent_tests;
/// Helpers for tests of probers, here and in the crates that use them (feature `testing`).
#[cfg(any(test, feature = "testing"))]
pub mod test_support;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod walk_tests;
