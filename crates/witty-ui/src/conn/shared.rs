//! The state the connection's threads and its handle share: the connection's
//! state, whether to stop, whether the server said it is exiting, and the
//! protocol version. [`Shared`] itself (and
//! its fields) stays in the parent; this module holds its methods and the
//! poison-tolerant `lock`.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crossbeam_channel::Sender;

use super::{ConnState, Incoming, Shared};

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(ConnState::Connecting),
            stop: AtomicBool::new(false),
            proto: AtomicU32::new(0),
            exiting: AtomicBool::new(false),
        }
    }

    /// Whether the connection can still carry messages.
    pub(super) fn live(&self) -> bool {
        matches!(*lock(&self.state), ConnState::Connecting | ConnState::Ready)
    }

    pub(super) fn proto(&self) -> Option<u32> {
        Some(self.proto.load(Ordering::SeqCst)).filter(|&p| p != 0)
    }

    /// Ends the connection as `state` unless it already ended for a known
    /// reason (a later EOF must not turn `Closed` into `ServerGone`), and
    /// queues [`Incoming::End`] for the window while it holds the state's
    /// lock: whoever sees the end in the state finds the end queued, behind
    /// every message before it. Only the call that ends it queues one.
    pub(super) fn end_with(&self, state: ConnState, incoming: &Sender<Incoming>) {
        let mut cur = lock(&self.state);
        if matches!(*cur, ConnState::Connecting | ConnState::Ready) {
            *cur = state;
            // Unbounded, so the send never blocks under the lock; a window gone takes nothing more.
            let _ = incoming.send(Incoming::End(cur.clone()));
        }
    }
}
