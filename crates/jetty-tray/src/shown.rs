//! The record of the notifications on screen, so the next helper closes what this one left (issue #357).
//!
//! A helper that ends abnormally (a crash, a lost bus connection) leaves its notifications on screen, and the helper
//! the server starts next does not know their ids: a click on one does nothing and nothing withdraws it. So every
//! notification shown is recorded, with the server that gave its id, and forgotten when it is closed; the next
//! helper's first call (at its start) closes whatever the record still names, each at its own server, and clears it.
//!
//! [`RecordingNotifier`] wraps the real [`Notifier`] and keeps the [`ShownRecord`]; [`FileShown`] keeps the record in
//! the folder the binary names, one file per helper process: two helpers overlap at a server handover (the old one
//! still closing while the new one shows), and each writes only its own file, so neither erases the other's entries
//! (issue #359).

mod file;

use crate::TrayError;
use crate::model::{Notification, Shown};
use crate::ports::{Notifier, ShownStore};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The most notifications recorded; the oldest are dropped first.
const MAX_ENTRIES: usize = 128;

pub use file::{FileShown, ProcessKey};

/// The record of the notifications on screen, shared by every [`RecordingNotifier`] on it (its clones are the same
/// record): a retired client's worker may still be closing while the new client's shows.
#[derive(Clone)]
pub struct ShownRecord {
    state: Arc<Mutex<RecordState>>,
}

/// What the record's lock guards.
struct RecordState {
    store: Box<dyn ShownStore>,
    /// The notifications on screen, oldest first: each its id and the server that gave it.
    shown: VecDeque<(u32, String)>,
    /// Whether the entries read at the start have been taken to close.
    cleaned: bool,
}

impl std::fmt::Debug for ShownRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.lock();
        f.debug_struct("ShownRecord")
            .field("shown", &state.shown)
            .field("cleaned", &state.cleaned)
            .finish_non_exhaustive()
    }
}

impl ShownRecord {
    /// The record kept by `store`, starting from what it holds (the newest 128): those are what a
    /// previous helper left on screen, closed by the first notification call through any notifier on the record.
    pub fn new(store: Box<dyn ShownStore>) -> Self {
        let mut shown: VecDeque<_> = store.load().into();
        while shown.len() > MAX_ENTRIES {
            shown.pop_front();
        }
        Self {
            state: Arc::new(Mutex::new(RecordState {
                store,
                shown,
                cleaned: false,
            })),
        }
    }

    /// Forgets the notification `id` that `server` gave (it closed); nothing if the record does not name it.
    pub fn forget(&self, id: u32, server: &str) {
        let mut state = self.lock();
        let before = state.shown.len();
        state.shown.retain(|(i, s)| !(*i == id && s == server));
        if state.shown.len() != before {
            state.save();
        }
    }

    /// Records the notification `id` that `server` gave, dropping the oldest beyond [`MAX_ENTRIES`].
    fn remember(&self, id: u32, server: &str) {
        let mut state = self.lock();
        state.shown.retain(|(i, s)| !(*i == id && s == server));
        state.shown.push_back((id, server.to_owned()));
        while state.shown.len() > MAX_ENTRIES {
            state.shown.pop_front();
        }
        state.save();
    }

    /// The entries the previous helper left, taken out of the record, the first time it is asked; empty after.
    fn take_left_over(&self) -> Vec<(u32, String)> {
        let mut state = self.lock();
        if state.cleaned {
            return Vec::new();
        }
        state.cleaned = true;
        let left: Vec<_> = state.shown.drain(..).collect();
        if !left.is_empty() {
            state.save();
        }
        left
    }

    fn lock(&self) -> MutexGuard<'_, RecordState> {
        // A panic while the lock was held leaves the entries a valid list (each change is one step, the save
        // reads them only), so the record carries on rather than taking the notifier down with it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl RecordState {
    /// Saves the entries; a failure is logged (the record is a best effort, never a reason to fail a call).
    fn save(&self) {
        let shown: Vec<_> = self.shown.iter().cloned().collect();
        if let Err(e) = self.store.save(&shown) {
            tracing::warn!(error = %e, "the tray's notification record could not be saved");
        }
    }
}

/// A `Notifier` that keeps a [`ShownRecord`] of what `inner` shows: a show is recorded, a close forgets it. Its
/// first call (the first through any notifier on the record; the worker's first is `body_markup`, at every client
/// start) first closes what the record held at the start, each at its own server.
///
/// The record's lock is never held across a call to `inner`, which may block for seconds.
#[derive(Debug)]
pub struct RecordingNotifier<N: Notifier> {
    inner: N,
    record: ShownRecord,
}

impl<N: Notifier> RecordingNotifier<N> {
    /// A notifier that shows and closes through `inner` and keeps `record`.
    pub fn new(inner: N, record: ShownRecord) -> Self {
        Self { inner, record }
    }

    /// Closes what the previous helper left on screen, once per record; a failure is logged (the server may have
    /// gone, or the user closed it).
    fn close_left_over(&self) {
        for (id, server) in self.record.take_left_over() {
            if let Err(e) = self.inner.close(id, &server) {
                tracing::debug!(error = %e, id, server, "a notification left on screen could not be closed");
            }
        }
    }
}

impl<N: Notifier> Notifier for RecordingNotifier<N> {
    fn body_markup(&self) -> Result<bool, TrayError> {
        self.close_left_over();
        self.inner.body_markup()
    }

    fn notify(&self, n: &Notification) -> Result<Shown, TrayError> {
        self.close_left_over();
        let shown = self.inner.notify(n)?;
        self.record.remember(shown.id, &shown.server);
        Ok(shown)
    }

    /// Closes the notification and forgets it whether or not the call succeeds; forgotten after the call, so a
    /// helper that dies during it leaves the next one the id.
    fn close(&self, id: u32, server: &str) -> Result<(), TrayError> {
        self.close_left_over();
        let result = self.inner.close(id, server);
        self.record.forget(id, server);
        result
    }
}

/// A notifier that is recorded when the helper has a [`ShownRecord`] and is `inner` as it is when it has none.
#[derive(Debug)]
pub enum MaybeRecording<N: Notifier> {
    /// Shows are recorded.
    Recording(RecordingNotifier<N>),
    /// No record: calls go straight to the notifier.
    Plain(N),
}

impl<N: Notifier> MaybeRecording<N> {
    /// `inner`, recording into `record` when there is one.
    pub fn new(inner: N, record: Option<&ShownRecord>) -> Self {
        match record {
            Some(r) => Self::Recording(RecordingNotifier::new(inner, r.clone())),
            None => Self::Plain(inner),
        }
    }
}

impl<N: Notifier> Notifier for MaybeRecording<N> {
    fn body_markup(&self) -> Result<bool, TrayError> {
        match self {
            Self::Recording(n) => n.body_markup(),
            Self::Plain(n) => n.body_markup(),
        }
    }

    fn notify(&self, n: &Notification) -> Result<Shown, TrayError> {
        match self {
            Self::Recording(r) => r.notify(n),
            Self::Plain(p) => p.notify(n),
        }
    }

    fn close(&self, id: u32, server: &str) -> Result<(), TrayError> {
        match self {
            Self::Recording(n) => n.close(id, server),
            Self::Plain(n) => n.close(id, server),
        }
    }
}

#[cfg(test)]
mod tests;
