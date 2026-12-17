//! Reaping `git` children without waiting on the context host thread.
//!
//! A killed child normally exits at once, but one in uninterruptible sleep (`D`
//! state, on a dead mount) does not die until the mount answers, and its reap
//! would wait as long. A [`Reaper`] waits [`REAP_WAIT`] for it on the caller's
//! thread, then hands the reap to a thread of its own; at [`MAX_UNREAPED`]
//! such threads `git` is not started.

use std::process::Child;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, TryRecvError, bounded};
use witty_platform::ProcessHandle;
use tracing::warn;

/// How long a killed child may take to exit before its reap moves to a reaper
/// thread.
pub(crate) const REAP_WAIT: Duration = Duration::from_millis(100);
/// The most killed children waiting on reaper threads; at it, `git` is not
/// started.
pub(crate) const MAX_UNREAPED: usize = 16;
/// A reaper thread's name.
const REAPER_NAME: &str = "witty-ctx-reap";

/// Reaps children: at once when they have exited, otherwise on a thread that
/// waits for them. Keeps the end signal of every such thread, so a caller can
/// stop starting children while [`MAX_UNREAPED`] are waiting.
pub(crate) struct Reaper {
    /// One per reaper thread; disconnects when the thread ends.
    waiting: Vec<Receiver<()>>,
    /// The cap's warning has been logged since the reaper last fell below it.
    told_full: bool,
}

impl Reaper {
    pub(crate) fn new() -> Self {
        Self {
            waiting: Vec::new(),
            told_full: false,
        }
    }

    /// Reaps `child`, which has been killed or has exited. When `pidfd` says it
    /// exits within `within`, the reap is inline (and returns at once);
    /// otherwise, and always without a `pidfd`, a reaper thread waits for it.
    pub(crate) fn reap(
        &mut self,
        mut child: Child,
        pidfd: Option<&ProcessHandle>,
        within: Duration,
    ) {
        if pidfd.is_some_and(|p| matches!(p.wait_exit(within), Ok(true))) {
            // It has exited: this returns at once.
            let _ = child.wait();
            return;
        }
        if let Some(ended) = reap_on_thread(child) {
            self.waiting.push(ended);
        }
    }

    /// Whether [`MAX_UNREAPED`] children are waiting on reaper threads. Drops
    /// the threads that have ended first, and warns once each time it becomes
    /// full.
    pub(crate) fn full(&mut self) -> bool {
        self.waiting.retain(|ended| !has_ended(ended));
        if self.waiting.len() < MAX_UNREAPED {
            self.told_full = false;
            return false;
        }
        if !self.told_full {
            self.told_full = true;
            warn!(
                waiting = self.waiting.len(),
                "killed git children have not exited; git is not started until one does"
            );
        }
        true
    }

    /// How many reaper threads have not been seen to end.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// Waits up to `within` for the reaper threads to end, drops the ended
    /// ones, and is true when none are left.
    #[cfg(test)]
    pub(crate) fn settle(&mut self, within: Duration) -> bool {
        let deadline = std::time::Instant::now() + within;
        self.waiting.retain(|ended| {
            !matches!(
                ended.recv_deadline(deadline),
                Err(crossbeam_channel::RecvTimeoutError::Disconnected)
            )
        });
        self.full();
        self.waiting.is_empty()
    }
}

/// A child just spawned, on its way from the spawning thread to its caller.
///
/// The spawn runs as a probe (it can hang in the `PATH` search or the exec on
/// a dead mount), and a caller that gave up on the probe never takes the
/// child. Then the child arrives later, wherever the probe's value is dropped
/// (the abandoned probe worker, usually), and nobody would kill or reap it:
/// dropping a `Spawned` that still holds its child kills it (`SIGKILL`) and
/// reaps it on a new detached thread, so the dropping thread never waits.
pub(crate) struct Spawned(Option<Child>);

impl Spawned {
    pub(crate) fn new(child: Child) -> Self {
        Self(Some(child))
    }

    /// The child, which the caller now kills and reaps.
    pub(crate) fn take(&mut self) -> Option<Child> {
        self.0.take()
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            // Nobody keeps this end signal: no `Reaper` lives here. One comes
            // only from a spawn that outlived its probe (which held spawning),
            // and it lives on only while the killed child does not exit.
            let _ = reap_on_thread(child);
        }
    }
}

/// Whether the thread behind `ended` has ended.
fn has_ended(ended: &Receiver<()>) -> bool {
    matches!(ended.try_recv(), Err(TryRecvError::Disconnected))
}

/// Starts a thread that reaps `child` and ends; the returned end signal
/// disconnects when it does. If the thread cannot be started (resource
/// exhaustion only), warns and drops the child unreaped: it stays a zombie
/// until the server exits.
fn reap_on_thread(mut child: Child) -> Option<Receiver<()>> {
    let (alive, ended) = bounded::<()>(0);
    let started = thread::Builder::new()
        .name(REAPER_NAME.to_owned())
        .spawn(move || {
            // Held for the thread's life: its drop is the end signal.
            let _alive = alive;
            let _ = child.wait();
        });
    match started {
        Ok(_) => Some(ended),
        Err(e) => {
            warn!(error = %e, "a git child could not be reaped: no thread for it");
            None
        }
    }
}

#[cfg(test)]
mod tests;
