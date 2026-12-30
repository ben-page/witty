//! The clock, read once per loop turn.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use witty_core::{UnixMillis, UnixSeconds};

/// One reading of both clocks. The router reads it once after its wait ends
/// and keeps it for the turn, so every timer and every record's close time in
/// a turn sees the same `now`, and a test chooses both clocks by building one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moment {
    /// The monotonic clock: deadlines and the status clock.
    pub at: Instant,
    /// The wall clock: stamps on Recently closed records.
    pub unix: UnixSeconds,
    /// The same moment on the wall clock in milliseconds: what messages between agents are timed by.
    pub unix_ms: UnixMillis,
}

impl Moment {
    /// Reads both clocks. The only place the router's clocks are read, apart
    /// from the exceptions the router names (the exit's bounded waits and
    /// `name_seed`).
    pub(crate) fn read() -> Self {
        let unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Self {
            at: Instant::now(),
            unix: UnixSeconds(unix.as_secs()),
            unix_ms: UnixMillis(u64::try_from(unix.as_millis()).unwrap_or(u64::MAX)),
        }
    }
}
