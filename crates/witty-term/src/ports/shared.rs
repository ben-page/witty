//! The owner of one terminal's emulator state.
//!
//! The reader thread feeds PTY output into a [`TermState`] while the server's
//! sessions read, scroll and resize it, so the state is shared. [`SharedTerm`] is the
//! only type that names the lock; every port and every caller goes through its
//! three doors. Two take the lock: [`SharedTerm::with`] and
//! [`SharedTerm::try_lock_for`]. The third, [`SharedTerm::input_modes`], never
//! does: it reads a copy of what encoding input needs, so it waits for no parse.
//!
//! The rules:
//! - Hold the lock briefly: do what you need under it, then let it go.
//! - Never hold it across a send, a write to the PTY, or any call that can
//!   wait on another thread. Copy out what you need first.
//! - [`SharedTerm::with`] waits for as long as another holds the lock. It is for
//!   the reader, and for a thread that no window waits for, such as the one that
//!   sends the screens in an upgrade.
//! - The router, which must never wait for a terminal, takes no lock: it reads
//!   what input needs with [`SharedTerm::input_modes`], and hands the rest to
//!   the window's session. [`SharedTerm::try_lock_for`] is for a session's
//!   responsive wait, to scroll, resize, query or snapshot: it has to give up
//!   and answer when the reader holds the lock.
//! - The lock does not poison: a panic inside [`SharedTerm::with`] leaves the
//!   state as it was when the panic began, usable by the next caller.
//! - Every release of the lock publishes the input modes first, whatever the
//!   holder did and also when it panicked. So whoever hears of a change made
//!   under the lock after its release finds the modes that came with it.
//! - Lock order: the terminal, then the cell the modes are published in. The
//!   cell is held for one copy, and nothing is locked under it.

use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::{Mutex, MutexGuard};

use crate::{InputModes, TermState};

/// A terminal's emulator state, shared between its reader thread and the
/// server. Cloning shares the same state. See the module docs for the rules.
#[derive(Clone)]
pub struct SharedTerm(Arc<Shared>);

struct Shared {
    state: Mutex<TermState>,
    // Never held with state. A slow reader needs only the latest choice.
    colors: Mutex<Option<crate::TerminalColors>>,
    /// The state's input modes as of the last release of its lock.
    input_modes: Mutex<InputModes>,
}

impl SharedTerm {
    /// Replace a pending scheme without taking the terminal lock.
    pub fn offer_colors(&self, colors: crate::TerminalColors) {
        *self.0.colors.lock() = Some(colors);
    }
    /// The reader takes any pending change between batches.
    pub fn take_colors(&self) -> Option<crate::TerminalColors> {
        self.0.colors.lock().take()
    }

    /// Wraps `state` for sharing.
    #[must_use]
    pub fn new(state: TermState) -> Self {
        Self(Arc::new(Shared {
            input_modes: Mutex::new(state.input_modes()),
            state: Mutex::new(state),
            colors: Mutex::new(None),
        }))
    }

    /// Waits for the lock, runs `f` on the state and releases it.
    pub fn with<R>(&self, f: impl FnOnce(&mut TermState) -> R) -> R {
        f(&mut self.guard(self.0.state.lock()))
    }

    /// The lock, or `None` if another thread still holds it after `wait`.
    /// For a session's responsive wait, which answers its window in between.
    #[must_use]
    pub fn try_lock_for(&self, wait: Duration) -> Option<TermGuard<'_>> {
        let state = self.0.state.try_lock_for(wait)?;
        Some(self.guard(state))
    }

    /// What encoding input needs, as of the last release of the lock. Never
    /// waits for the lock: while another thread parses, this is the state
    /// before that parse.
    #[must_use]
    pub fn input_modes(&self) -> InputModes {
        *self.0.input_modes.lock()
    }

    fn guard<'a>(&'a self, state: MutexGuard<'a, TermState>) -> TermGuard<'a> {
        TermGuard {
            state,
            input_modes: &self.0.input_modes,
        }
    }
}

/// The lock on a terminal's state, held until dropped. Derefs to [`TermState`].
/// Dropping it publishes the state's input modes, then releases the lock.
pub struct TermGuard<'a> {
    state: MutexGuard<'a, TermState>,
    input_modes: &'a Mutex<InputModes>,
}

impl Drop for TermGuard<'_> {
    /// Runs before the fields are dropped, so the terminal's lock is still held.
    fn drop(&mut self) {
        *self.input_modes.lock() = self.state.input_modes();
    }
}

impl Deref for TermGuard<'_> {
    type Target = TermState;
    fn deref(&self) -> &TermState {
        &self.state
    }
}

impl DerefMut for TermGuard<'_> {
    fn deref_mut(&mut self) -> &mut TermState {
        &mut self.state
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::mpsc;
    use std::thread;
    use std::time::Instant;

    use super::*;
    use crate::EventBatch;

    /// The upper bound of a wait that should end well before it.
    const LIVENESS: Duration = Duration::from_secs(10);

    fn shared() -> SharedTerm {
        SharedTerm::new(TermState::new(10, 3, 0))
    }

    /// The program sets (`on`) or resets bracketed paste.
    fn bracketed_paste(state: &mut TermState, on: bool) {
        let bytes = if on { b"\x1b[?2004h" } else { b"\x1b[?2004l" };
        state.feed(bytes, Instant::now(), &mut EventBatch::new());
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

    #[test]
    fn input_modes_never_take_the_terminal_lock() {
        let t = shared();
        let (read_tx, read_rx) = mpsc::channel();
        let mut held = t.try_lock_for(LIVENESS).expect("nobody holds the lock");
        bracketed_paste(&mut held, true);
        let reader = {
            let t = t.clone();
            thread::spawn(move || read_tx.send(t.input_modes().bracketed_paste()))
        };
        let while_held = read_rx.recv_timeout(LIVENESS);
        drop(held);
        let sent = reader.join().expect("the reader");
        assert_eq!(while_held, Ok(false), "the modes of the last release");
        assert_eq!(sent, Ok(()));
        assert!(t.input_modes().bracketed_paste());
    }

    #[test]
    fn every_way_out_of_the_lock_publishes() {
        let t = shared();
        let published = || t.input_modes().bracketed_paste();
        let lock = || t.try_lock_for(LIVENESS).expect("nobody holds the lock");
        assert!(!published());

        t.with(|s| bracketed_paste(s, true));
        assert!(published(), "`with` returned");
        bracketed_paste(&mut lock(), false);
        assert!(!published(), "a guard was dropped");

        let hit = catch_unwind(AssertUnwindSafe(|| {
            t.with(|s| {
                bracketed_paste(s, true);
                panic!("boom");
            });
        }));
        assert!(hit.is_err());
        assert!(published(), "a closure panicked in `with`");
        let hit = catch_unwind(AssertUnwindSafe(|| {
            let mut held = lock();
            bracketed_paste(&mut held, false);
            panic!("boom");
        }));
        assert!(hit.is_err());
        assert!(!published(), "a guard's holder panicked");

        // Another terminal's state in place of this one, as a whole.
        let mut other = TermState::new(10, 3, 0);
        bracketed_paste(&mut other, true);
        t.with(|s| *s = other);
        assert!(published(), "the state was replaced in `with`");
        *lock() = TermState::new(10, 3, 0);
        assert!(!published(), "the state was replaced through a guard");

        // A state that arrives with modes set is published before anyone takes the lock.
        let mut taken_over = TermState::new(10, 3, 0);
        bracketed_paste(&mut taken_over, true);
        assert!(SharedTerm::new(taken_over).input_modes().bracketed_paste());
    }

    #[test]
    fn the_modes_are_published_before_the_lock_is_let_go() {
        let t = shared();
        // With the cell held here, the holder below cannot publish, so it must keep the terminal's lock.
        let cell = t.0.input_modes.lock();
        let (holding_tx, holding_rx) = mpsc::channel();
        let holder = {
            let t = t.clone();
            thread::spawn(move || {
                t.with(|s| {
                    bracketed_paste(s, true);
                    holding_tx.send(()).expect("the test listens");
                });
            })
        };
        let holding = holding_rx.recv_timeout(LIVENESS);
        // A wait for what must not come: a slow machine can only make a wrong order pass here, never fail a right one.
        let let_go = t.0.state.try_lock_for(Duration::from_millis(100)).is_some();
        drop(cell);
        holder.join().expect("the holder");
        assert_eq!(holding, Ok(()));
        assert!(!let_go, "the lock was let go with the modes unpublished");
        assert!(t.input_modes().bracketed_paste());
    }
}
