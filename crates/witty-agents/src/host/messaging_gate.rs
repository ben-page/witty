//! Whether agents' configurations may be changed. An upgrade ends this process, and a setup in it: it begins only while
//! none runs, and none is started from then on.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Default)]
pub(super) struct Gate(Mutex<State>);

#[derive(Default)]
struct State {
    held: bool,
    /// How many passes there are.
    out: usize,
}

/// Lets one agent's configuration be changed. No upgrade begins until it is dropped.
pub(super) struct Pass(Arc<Gate>);

impl Gate {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets no change begin, unless one runs.
    pub(super) fn hold(&self) -> bool {
        let mut state = self.state();
        state.held |= state.out == 0;
        state.held
    }

    /// Lets changes begin again. Whether they could not.
    pub(super) fn release(&self) -> bool {
        std::mem::take(&mut self.state().held)
    }

    #[cfg(test)]
    pub(super) fn is_held(&self) -> bool {
        self.state().held
    }

    /// A change begins, if it may.
    pub(super) fn enter(self: &Arc<Self>) -> Option<Pass> {
        let mut state = self.state();
        if state.held {
            return None;
        }
        state.out += 1;
        Some(Pass(Arc::clone(self)))
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        self.0.state().out -= 1;
    }
}
