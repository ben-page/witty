//! The owner of one terminal's emulator state.
//!
//! The reader thread feeds PTY output into a [`TermState`] while the server's
//! router and sessions read it, so the state is shared. [`SharedTerm`] is the
//! only type that names the lock; every port and every caller goes through its
//! two doors.
//!
//! The rules:
//! - Hold the lock briefly: do what you need under it, then let it go.
//! - Never hold it across a send, a write to the PTY, or any call that can
//!   wait on another thread. Copy out what you need first.
//! - The router (which must never block for long) uses [`SharedTerm::with`]
//!   only. [`SharedTerm::try_lock_for`] is for a session's responsive wait,
//!   which has to give up and answer when the reader holds the lock.
//! - The lock does not poison: a panic inside [`SharedTerm::with`] leaves the
//!   state as it was when the panic began, usable by the next caller.

use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::time::Duration;

use jetty_term::TermState;
use parking_lot::{Mutex, MutexGuard};

/// A terminal's emulator state, shared between its reader thread and the
/// server. Cloning shares the same state. See the module docs for the rules.
#[derive(Clone)]
pub struct SharedTerm(Arc<Mutex<TermState>>);

impl SharedTerm {
    /// Wraps `state` for sharing.
    #[must_use]
    pub fn new(state: TermState) -> Self {
        Self(Arc::new(Mutex::new(state)))
    }

    /// Waits for the lock, runs `f` on the state and releases it.
    pub fn with<R>(&self, f: impl FnOnce(&mut TermState) -> R) -> R {
        f(&mut self.0.lock())
    }

    /// The lock, or `None` if another thread still holds it after `wait`.
    /// For a session's responsive wait only; the router uses [`Self::with`].
    #[must_use]
    pub fn try_lock_for(&self, wait: Duration) -> Option<TermGuard<'_>> {
        self.0.try_lock_for(wait).map(TermGuard)
    }
}

/// The lock on a terminal's state, held until dropped. Derefs to [`TermState`].
pub struct TermGuard<'a>(MutexGuard<'a, TermState>);

impl Deref for TermGuard<'_> {
    type Target = TermState;
    fn deref(&self) -> &TermState {
        &self.0
    }
}

impl DerefMut for TermGuard<'_> {
    fn deref_mut(&mut self) -> &mut TermState {
        &mut self.0
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::mpsc;
    use std::thread;

    use super::*;

    fn shared() -> SharedTerm {
        SharedTerm::new(TermState::new(10, 3, 0))
    }

    #[test]
    fn with_returns_what_the_closure_returns() {
        let t = shared();
        assert_eq!(t.with(|s| s.sync_deadline()), None);
        assert_eq!(t.with(|_| 7), 7);
    }

    #[test]
    fn try_lock_for_gives_up_while_another_thread_holds_the_lock() {
        let t = shared();
        let (held_tx, held_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let holder = {
            let t = t.clone();
            thread::spawn(move || {
                t.with(|_| {
                    held_tx.send(()).expect("test thread listens");
                    release_rx.recv().expect("test thread releases");
                });
            })
        };
        held_rx.recv().expect("the holder has the lock");
        assert!(t.try_lock_for(Duration::from_millis(1)).is_none());
        release_tx.send(()).expect("the holder waits");
        holder.join().expect("holder");
        assert!(t.try_lock_for(Duration::from_millis(1)).is_some());
    }

    #[test]
    fn a_panic_inside_with_leaves_the_state_usable() {
        let t = shared();
        let hit = catch_unwind(AssertUnwindSafe(|| t.with(|_| panic!("boom"))));
        assert!(hit.is_err());
        assert_eq!(t.with(|s| s.sync_deadline()), None);
        assert!(t.try_lock_for(Duration::from_millis(1)).is_some());
    }
}
