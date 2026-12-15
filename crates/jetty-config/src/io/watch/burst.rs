//! The debounce loop over an event source: a burst of events, ended by a
//! quiet gap as long as the debounce, makes one call.

use std::ops::ControlFlow;
use std::sync::mpsc;
use std::time::Duration;

/// What an event source gives when asked for its next event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Next {
    /// An event came.
    Event,
    /// No event came within the limit of the ask.
    Quiet,
    /// The source is closed: no event will come.
    Closed,
}

/// A source of events the debounce loop waits on.
pub(super) trait Events {
    /// Waits for the next event: with `None` until one comes or the source
    /// closes, with `Some(limit)` for at most `limit`. [`Next::Quiet`] is
    /// only possible with a limit.
    fn next(&mut self, quiet_for: Option<Duration>) -> Next;
}

/// The watcher's channel: each `()` is a change to the file.
impl Events for mpsc::Receiver<()> {
    fn next(&mut self, quiet_for: Option<Duration>) -> Next {
        match quiet_for {
            None => match self.recv() {
                Ok(()) => Next::Event,
                Err(mpsc::RecvError) => Next::Closed,
            },
            Some(limit) => match self.recv_timeout(limit) {
                Ok(()) => Next::Event,
                Err(mpsc::RecvTimeoutError::Timeout) => Next::Quiet,
                Err(mpsc::RecvTimeoutError::Disconnected) => Next::Closed,
            },
        }
    }
}

/// Calls `burst_end` once after each burst of `events`: it waits with no
/// limit for a burst's first event, then with `debounce` until the source is
/// quiet. It returns when the source closes, mid-burst included (no call), or
/// when `burst_end` breaks.
pub(super) fn run(
    events: &mut impl Events,
    debounce: Duration,
    mut burst_end: impl FnMut() -> ControlFlow<()>,
) {
    loop {
        match events.next(None) {
            Next::Event => {}
            // A source that is quiet with no limit breaks the contract of
            // `Events`; it is treated as closed rather than spun on.
            Next::Quiet | Next::Closed => return,
        }
        loop {
            match events.next(Some(debounce)) {
                Next::Event => {}
                Next::Quiet => break,
                Next::Closed => return,
            }
        }
        if burst_end().is_break() {
            return;
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
