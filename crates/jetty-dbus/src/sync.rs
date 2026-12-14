//! The one lock helper the crate's connection, tray and test-bus code share.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Locks `m`, recovering the data if a holder panicked (every critical section here leaves it consistent).
pub(crate) fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
