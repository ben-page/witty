//! The refusal state of the filesystem probes: which calls are stuck, which paths cool down, and the cap.
//!
//! A [`ProbeGuard`] decides whether a call may run and records how it ended; the [`Prober`](super::Prober) runs it
//! on a worker with a deadline. Probers built on one guard share one stuck list, one cooling list, one cap and one
//! snapshot of the mount table, so a path or mount stuck in one prober is refused in every other, and the cap
//! ([`MAX_STUCK_PROBES`] unless [`ProbeGuard::with_max_stuck`] sets another) bounds the abandoned workers of them all.
//! The guard's lock is held only to read or record; never while a worker is awaited.
//!
//! A call is known by its worker's end signal: a worker runs one call at a time, and an abandoned one gets no other. A
//! walking call stands at the last path it named. That path moves from the running walks to the stuck list in
//! the same lock that marks the call abandoned, so a step is always recorded in the one the timeout reads.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, TryRecvError};
use tracing::warn;

use super::{
    COOL_DOWN_MAX, COOL_DOWN_START, MAX_COOLING, MAX_STUCK_PROBES, PathKind, ProbeError,
    is_absolute, is_under,
};
use crate::MountTable;

#[cfg(any(test, feature = "testing"))]
mod hooks;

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
    /// A manual retry can ignore cooling for this handle and its clones.
    retry_slow: bool,
}

/// What a [`ProbeGuard`] keeps.
struct State {
    /// The clock for cool-downs.
    now: Clock,
    /// The most abandoned workers: [`MAX_STUCK_PROBES`] unless [`ProbeGuard::with_max_stuck`] set another.
    max_stuck: usize,
    /// When set, in-flight calls reserve space before they start, under the same lock as the stuck list.
    active: Option<usize>,
    /// The abandoned workers, at most `max_stuck`. The cap is checked before a call, so only calls running
    /// at once could pass it. Probers that share a thread (the context host's do) keep it exact; probers on
    /// several threads could overshoot it, by the calls in flight.
    stuck: Vec<Stuck>,
    /// The walking calls that run inside their deadline and have named a path: at most one per prober.
    walking: Vec<Walking>,
    /// The paths cooling down, or expired and waiting for an answer in time.
    cooling: Vec<Cooling>,
    /// The cap's warning has been logged since the stuck list last fell below it.
    told_full: bool,
    /// The mount points from the last table read that answered; empty until one does.
    mounts: Vec<String>,
}

/// A walking call inside its deadline: the last path it named, and its worker's end signal, which names the call.
struct Walking {
    /// The canonical path the call is about to touch, or touches.
    at: String,
    /// The end signal of the call's worker; only compared.
    ended: Receiver<Instant>,
}

/// An abandoned worker: the path of its stuck call, its mount once known, and its end signal.
struct Stuck {
    /// The path the stuck call touches; a walk that moves on changes it.
    path: String,
    /// The longest mount point `path` lies under, while `table_read`; `None` for a path not known to be canonical
    /// (only a canonical path names its mount; see the `probe` module), a relative one, or before that read.
    mount: Option<String>,
    /// The table read after this call timed out has answered, so the last table is no older than that. Without it the
    /// call takes no mount, also when it moves on: an older table lacks the mounts made since, and by it a path on one
    /// of them is on the healthy mount above. Bound: with probers on two threads, an older read that finishes last can
    /// replace a newer table; no guard is shared across threads today.
    table_read: bool,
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

/// Released on every return, including failure to start a worker. A timeout moves it to the stuck list.
pub(super) struct Reservation(Option<ProbeGuard>);

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(guard) = &self.0
            && let Some(active) = &mut guard.lock().active
        {
            *active -= 1;
        }
    }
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
                max_stuck: MAX_STUCK_PROBES,
                active: None,
                stuck: Vec::new(),
                walking: Vec::new(),
                cooling: Vec::new(),
                told_full: false,
                mounts: Vec::new(),
            })),
            table,
            retry_slow: false,
        }
    }

    /// This guard, keeping at most `max` stuck calls (at least 1) in place of [`MAX_STUCK_PROBES`]; at it every call
    /// is refused. Set it when the guard is built, before it is cloned: clones share one cap.
    #[must_use]
    pub fn with_max_stuck(self, max: usize) -> Self {
        self.lock().max_stuck = max.max(1);
        self
    }

    /// As [`Self::with_max_stuck`], counting calls still in progress too. Use before cloning to share
    /// one strict cap between concurrent callers, including their mount table reads.
    #[must_use]
    pub fn with_max_active(self, max: usize) -> Self {
        {
            let mut state = self.lock();
            state.max_stuck = max.max(1);
            state.active.get_or_insert(0);
        }
        self
    }

    /// Allow a manual retry of slow paths, including symlink steps. Other handles keep their cooldowns.
    /// A live stall, its mount, a full guard and the mount table's own cooldown still refuse the call.
    #[must_use]
    pub fn retry_slow(mut self) -> Self {
        self.retry_slow = true;
        self
    }

    /// Admits a call on `path`, giving the clock its return time is taken on; or refuses it when `path` is (or is
    /// under) a stuck call's path or a cooling one, when its mount (the longest point of the snapshot it lies
    /// under) equals a stuck call's mount, or when the most workers are stuck. First drops the stuck workers that
    /// have ended; their paths cool down.
    pub(super) fn admit(&self, path: &str) -> Result<(Clock, Reservation), ProbeError> {
        let mut state = self.lock();
        let now = (state.now)();
        state.reap(now);
        state.refuse(
            path,
            None,
            now,
            self.retry_slow && path != super::MOUNT_TABLE_KEY,
        )?;
        let busy = state.stuck.len() + state.active.unwrap_or_default();
        if busy >= state.max_stuck {
            if state.stuck.len() >= state.max_stuck && !state.told_full {
                state.told_full = true;
                warn!(
                    stuck = state.stuck.len(),
                    "filesystem calls are stuck; more are refused until one returns"
                );
            }
            return Err(ProbeError::Full(busy));
        }
        let reservation = state.active.as_mut().map(|active| {
            *active += 1;
            self.clone()
        });
        Ok((Arc::clone(&state.now), Reservation(reservation)))
    }

    /// Records that the call whose worker signals on `call` is about to touch `canonical`: in its stuck entry when it
    /// was abandoned, with the mount the last table gives if the read after its own timeout answered, else with none;
    /// or as where the running walk stands. Refuses as [`admit`](Self::admit) does, recording nothing, but never for
    /// the cap nor for the call's own entry.
    pub(crate) fn step(&self, call: &Receiver<Instant>, canonical: &str) -> Result<(), ProbeError> {
        let mut state = self.lock();
        let now = (state.now)();
        state.reap(now);
        state.refuse(canonical, Some(call), now, self.retry_slow)?;
        let State {
            stuck,
            walking,
            mounts,
            ..
        } = &mut *state;
        if let Some(s) = stuck.iter_mut().find(|s| s.ended.same_channel(call)) {
            canonical.clone_into(&mut s.path);
            s.mount = s
                .table_read
                .then(|| mount_of(canonical, mounts))
                .flatten()
                .map(str::to_owned);
        } else if let Some(w) = walking.iter_mut().find(|w| w.ended.same_channel(call)) {
            canonical.clone_into(&mut w.at);
        } else {
            walking.push(Walking {
                at: canonical.to_owned(),
                ended: call.clone(),
            });
        }
        Ok(())
    }

    /// Record a timely answer and clear cooldowns on the path and last step, including their ancestors.
    /// A manual retry bypasses those cooldowns for one call only, preserving them for other users.
    pub(crate) fn answered(&self, path: &str, call: &Receiver<Instant>) {
        let mut state = self.lock();
        let at = state.stop_walking(call);
        if self.retry_slow && path != super::MOUNT_TABLE_KEY {
            return;
        }
        state.cooling.retain(|c| {
            !is_under(path, &c.path) && !at.as_deref().is_some_and(|at| is_under(at, &c.path))
        });
    }

    /// Records that a call on `path`, of this `kind`, outlived its deadline: its worker is abandoned, and `ended` gets
    /// the time the call returned, then disconnects, when the worker's thread ends. The call stands at the last path it
    /// named, which is canonical, else at `path`; gives where, and the kind of that path. It has no mount until
    /// [`mounts_read`](Self::mounts_read) gives it one; a step after that gives it the new path's.
    pub(super) fn abandoned(
        &self,
        path: &str,
        kind: PathKind,
        ended: Receiver<Instant>,
        mut reservation: Reservation,
    ) -> (String, PathKind) {
        let mut state = self.lock();
        if reservation.0.take().is_some()
            && let Some(active) = &mut state.active
        {
            *active -= 1;
        }
        let (at, kind) = match state.stop_walking(&ended) {
            Some(at) => (at, PathKind::Canonical),
            None => (path.to_owned(), kind),
        };
        state.stuck.push(Stuck {
            path: at.clone(),
            mount: None,
            table_read: false,
            ended,
            returned: None,
        });
        (at, kind)
    }

    /// Records that the worker that signals on `call` ended without an answer: the walk it ran, if any, is over.
    pub(crate) fn lost(&self, call: &Receiver<Instant>) {
        self.lock().stop_walking(call);
    }

    /// The mount table to read after a call on a canonical path times out; `None` for a guard that never reads one.
    pub(crate) fn table(&self) -> Option<Arc<dyn MountTable>> {
        self.table.clone()
    }

    /// Records a table read that answered after the call whose worker signals on `ended` timed out: the snapshot
    /// becomes `points`, and that call, while it is still stuck, takes as its mount the longest point its path lies
    /// under, by string (the path it stands at now: a walk may have moved on since). Call it only for a call that
    /// stands at a canonical path: through a symlink the string names the link's mount, not the mount the call
    /// hangs in. Gives the mount it took, if any. Bound: with probers on two threads, an older read that finishes last
    /// can replace a newer table.
    pub(crate) fn mounts_read(
        &self,
        ended: &Receiver<Instant>,
        points: Vec<String>,
    ) -> Option<String> {
        let mut state = self.lock();
        let State { stuck, mounts, .. } = &mut *state;
        *mounts = points;
        let s = stuck.iter_mut().find(|s| s.ended.same_channel(ended))?;
        s.table_read = true;
        s.mount = mount_of(&s.path, mounts).map(str::to_owned);
        s.mount.clone()
    }

    /// The state. A poisoned lock is taken as it is: nothing panics while holding it, so the state is consistent.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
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
            .field("max_stuck", &state.max_stuck)
            .field("walking", &state.walking.len())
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
    /// Refuses a call that is to touch `path` when `path` is (or is under) a stuck call's path, when its mount (the
    /// longest point of the snapshot it lies under) equals a stuck call's mount, or when it is (or is under) a cooling
    /// path. `own` is the asking call's end signal when it runs already: its own entry refuses nothing. `now` is the
    /// guard's clock.
    fn refuse(
        &self,
        path: &str,
        own: Option<&Receiver<Instant>>,
        now: Instant,
        retry_slow: bool,
    ) -> Result<(), ProbeError> {
        let others = || {
            self.stuck
                .iter()
                .filter(|s| own.is_none_or(|own| !s.ended.same_channel(own)))
        };
        if let Some(s) = others().find(|s| is_under(path, &s.path)) {
            return Err(ProbeError::Blocked(s.path.clone()));
        }
        // The snapshot may hold hundreds of points: scanned only while a stuck call has a mount.
        if others().any(|s| s.mount.is_some())
            && let Some(mount) = mount_of(path, &self.mounts)
            && others().any(|s| s.mount.as_deref() == Some(mount))
        {
            return Err(ProbeError::MountBlocked(mount.to_owned()));
        }
        if retry_slow {
            return Ok(());
        }
        match self
            .cooling
            .iter()
            .find(|c| now < c.until && is_under(path, &c.path))
        {
            Some(c) => Err(ProbeError::Cooling(c.path.clone())),
            None => Ok(()),
        }
    }

    /// Drops the running walk whose worker signals on `call`, and gives the last path it named; `None` for a call that
    /// named none.
    fn stop_walking(&mut self, call: &Receiver<Instant>) -> Option<String> {
        let i = self
            .walking
            .iter()
            .position(|w| w.ended.same_channel(call))?;
        Some(self.walking.swap_remove(i).at)
    }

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
        if self.stuck.len() < self.max_stuck {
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
