//! The refusal state of the filesystem probes: which calls are stuck, which paths cool down, and the cap.
//!
//! A [`ProbeGuard`] decides whether a call may run and records how it ended; the [`Prober`](super::Prober) runs it
//! on a worker with a deadline. Probers built on one guard share one stuck list, one cooling list, one cap and one
//! snapshot of the mount table, so a path or mount stuck in one prober is refused in every other, and
//! [`MAX_STUCK_PROBES`] bounds the abandoned workers of them all. The guard's lock is held only to read or record;
//! never while a worker is awaited.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, TryRecvError};
use tracing::warn;

use super::{
    COOL_DOWN_MAX, COOL_DOWN_START, MAX_COOLING, MAX_STUCK_PROBES, ProbeError, is_absolute,
    is_under,
};
use crate::MountTable;

/// A clock: the guard's, for cool-downs and for the time a call returned.
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// The refusal state that probers share (the context host's two do): the stuck calls, the paths cooling down and the
/// cap (see the `probe` module for the rules). Clones share one state. Built at the composition root and handed to
/// each prober; a prober built without one keeps its own, which reads no mount table.
#[derive(Clone)]
pub struct ProbeGuard {
    /// The one state; its lock is never held while a worker is awaited.
    state: Arc<Mutex<State>>,
    /// The mount table, read through a prober after a call on a canonical path times out; `None` for a prober's
    /// own guard, which refuses by path only and never reads one.
    table: Option<Arc<dyn MountTable>>,
}

/// What a [`ProbeGuard`] keeps.
struct State {
    /// The clock for cool-downs.
    now: Clock,
    /// The abandoned workers, at most [`MAX_STUCK_PROBES`]. The cap is checked before a call, so only calls running
    /// at once could pass it. Probers that share a thread (the context host's do) keep it exact; probers on
    /// several threads could overshoot it, by the calls in flight.
    stuck: Vec<Stuck>,
    /// The paths cooling down, or expired and waiting for an answer in time.
    cooling: Vec<Cooling>,
    /// The cap's warning has been logged since the stuck list last fell below it.
    told_full: bool,
    /// The mount points from the last table read that answered; empty until one does.
    mounts: Vec<String>,
}

/// An abandoned worker: the path of its stuck call, its mount once known, and its end signal.
struct Stuck {
    /// The path the stuck call touches.
    path: String,
    /// The longest mount point `path` lies under, from the table read after the call timed out; `None` for a path
    /// not known to be canonical (only a canonical path names its mount; see the `probe` module), a relative one,
    /// or when that read gave no table.
    mount: Option<String>,
    /// Gets the time the stuck call returned, then disconnects, when the worker's thread ends.
    ended: Receiver<Instant>,
    /// The time taken from `ended`, once it came.
    returned: Option<Instant>,
}

impl Stuck {
    /// When the stuck call returned, once its worker has ended; `now` for a worker that ended without saying (not
    /// expected).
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

impl ProbeGuard {
    /// A guard on the real clock that reads `mounts` after a call on a canonical path times out, so the stuck call
    /// also refuses its mount.
    pub fn new(mounts: Arc<dyn MountTable>) -> Self {
        Self::build(Some(mounts), Arc::new(Instant::now))
    }

    /// A guard like [`new`](Self::new) that takes cool-down times from `now`.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn with_clock(mounts: Arc<dyn MountTable>, now: Clock) -> Self {
        Self::build(Some(mounts), now)
    }

    /// A prober's own guard, for a prober built without a shared one: it takes cool-down times from `now`, refuses
    /// by path only, and never reads a mount table.
    #[must_use]
    pub fn without_mounts(now: Clock) -> Self {
        Self::build(None, now)
    }

    /// A guard with no stuck, cooling or mount state.
    fn build(table: Option<Arc<dyn MountTable>>, now: Clock) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                now,
                stuck: Vec::new(),
                cooling: Vec::new(),
                told_full: false,
                mounts: Vec::new(),
            })),
            table,
        }
    }

    /// Admits a call on `path`, giving the clock its return time is taken on; or refuses it when `path` is (or is
    /// under) a stuck call's path or a cooling one, when its mount (the longest point of the snapshot it lies
    /// under) equals a stuck call's mount, or when the most workers are stuck. First drops the stuck workers that
    /// have ended; their paths cool down.
    pub(crate) fn admit(&self, path: &str) -> Result<Clock, ProbeError> {
        let mut state = self.lock();
        let now = (state.now)();
        state.reap(now);
        if let Some(s) = state.stuck.iter().find(|s| is_under(path, &s.path)) {
            return Err(ProbeError::Blocked(s.path.clone()));
        }
        // The snapshot may hold hundreds of points: scanned only while a stuck call has a mount.
        if state.stuck.iter().any(|s| s.mount.is_some())
            && let Some(mount) = mount_of(path, &state.mounts)
            && state
                .stuck
                .iter()
                .any(|s| s.mount.as_deref() == Some(mount))
        {
            return Err(ProbeError::MountBlocked(mount.to_owned()));
        }
        if let Some(c) = state
            .cooling
            .iter()
            .find(|c| now < c.until && is_under(path, &c.path))
        {
            return Err(ProbeError::Cooling(c.path.clone()));
        }
        if state.stuck.len() >= MAX_STUCK_PROBES {
            if !state.told_full {
                state.told_full = true;
                warn!(
                    stuck = state.stuck.len(),
                    "filesystem calls are stuck; more are refused until one returns"
                );
            }
            return Err(ProbeError::Full(state.stuck.len()));
        }
        Ok(Arc::clone(&state.now))
    }

    /// Records that a call on `path` answered in time: the cool-down of every cooling path that `path` is or lies
    /// under ends.
    pub(crate) fn answered(&self, path: &str) {
        self.lock().cooling.retain(|c| !is_under(path, &c.path));
    }

    /// Records that a call on `path` outlived its deadline: its worker is abandoned, and `ended` gets the time the
    /// call returned, then disconnects, when the worker's thread ends. The call has no mount until
    /// [`mounts_read`](Self::mounts_read) gives it one.
    pub(crate) fn abandoned(&self, path: &str, ended: Receiver<Instant>) {
        self.lock().stuck.push(Stuck {
            path: path.to_owned(),
            mount: None,
            ended,
            returned: None,
        });
    }

    /// The mount table to read after a call on a canonical path times out; `None` for a guard that never reads one.
    pub(crate) fn table(&self) -> Option<Arc<dyn MountTable>> {
        self.table.clone()
    }

    /// Records a table read that answered after the call whose worker signals on `ended` timed out: the snapshot
    /// becomes `points`, and that call, while it is still stuck, takes as its mount the longest point its path lies
    /// under, by string. Call it only for a call on a canonical path: through a symlink the string names the
    /// link's mount, not the mount the call hangs in. Gives the mount it took, if any.
    pub(crate) fn mounts_read(
        &self,
        ended: &Receiver<Instant>,
        points: Vec<String>,
    ) -> Option<String> {
        let mut state = self.lock();
        let State { stuck, mounts, .. } = &mut *state;
        *mounts = points;
        let s = stuck.iter_mut().find(|s| s.ended.same_channel(ended))?;
        s.mount = mount_of(&s.path, mounts).map(str::to_owned);
        s.mount.clone()
    }

    /// The state. A poisoned lock is taken as it is: nothing panics while holding it, so the state is consistent.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits up to `within` for the stuck workers to end, drops the ended ones, and is true when none are left.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn settle(&self, within: Duration) -> bool {
        self.await_returns(within);
        let mut state = self.lock();
        let now = (state.now)();
        state.reap(now);
        state.stuck.is_empty()
    }

    /// Waits up to `within` for the stuck workers to end, without noticing them as [`admit`](Self::admit) does, so
    /// a test can move the clock between a stuck call's return and the next call. Waits outside the lock.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn await_returns(&self, within: Duration) {
        let deadline = Instant::now() + within;
        let waiting: Vec<Receiver<Instant>> = self
            .lock()
            .stuck
            .iter()
            .filter(|s| s.returned.is_none())
            .map(|s| s.ended.clone())
            .collect();
        let mut came = Vec::new();
        for ended in waiting {
            // Gets the return time as the worker ends, or nothing when time is up.
            if let Ok(at) = ended.recv_deadline(deadline) {
                came.push((ended, at));
            }
        }
        let mut state = self.lock();
        for (ended, at) in came {
            if let Some(s) = state
                .stuck
                .iter_mut()
                .find(|s| s.ended.same_channel(&ended))
            {
                s.returned.get_or_insert(at);
            }
        }
    }

    /// Moves the clock forward by `by`, so a test can pass a cool-down without waiting.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn advance_clock(&self, by: Duration) {
        let mut state = self.lock();
        let before = Arc::clone(&state.now);
        state.now = Arc::new(move || before() + by);
    }

    /// How many paths are kept cooling.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn cooling(&self) -> usize {
        self.lock().cooling.len()
    }

    /// How many workers are stuck.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn stuck(&self) -> usize {
        self.lock().stuck.len()
    }
}

impl fmt::Debug for ProbeGuard {
    /// Never waits for the lock: while another thread holds it, only the type's name is shown.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = f.debug_struct("ProbeGuard");
        let state = match self.state.try_lock() {
            Ok(state) => state,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return out.finish_non_exhaustive(),
        };
        out.field("stuck", &state.stuck.len())
            .field("cooling", &state.cooling.len())
            .field("told_full", &state.told_full)
            .field("mounts", &state.mounts.len())
            .field("reads_mounts", &self.table.is_some())
            .finish_non_exhaustive()
    }
}

/// The mount of `path`: the longest point of `points` it lies under (by [`is_under`]); `None` for a relative path
/// (see [`is_absolute`]) or when no point holds it. Points carry no trailing `/` (except `/`), so the longest is the
/// deepest.
fn mount_of<'a>(path: &str, points: &'a [String]) -> Option<&'a str> {
    if !is_absolute(path) {
        return None;
    }
    points
        .iter()
        .filter(|point| is_under(path, point))
        .max_by_key(|point| point.len())
        .map(String::as_str)
}

impl State {
    /// Drops the stuck workers that have ended; their paths (never their mounts) cool down from when their calls
    /// returned. `now` is the guard's clock.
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

    /// Starts `path`'s cool-down at `returned`, when its stuck call returned: [`COOL_DOWN_START`], or twice its last
    /// one (at most [`COOL_DOWN_MAX`]) when it is already kept. `now` is the guard's clock.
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
}

#[cfg(test)]
mod mount_tests;
#[cfg(test)]
mod tests;
