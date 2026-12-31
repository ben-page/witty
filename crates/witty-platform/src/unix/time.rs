//! Time: the monotonic clock as plain nanoseconds, and a moment's local date and time and the next local midnight
//! through the C library's time zone rules (`localtime_r`, `mktime`), so daylight saving changes and the user's `TZ`
//! are honoured.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustix::time::{ClockId, clock_gettime};

/// Nanoseconds per second.
const NANOS: u64 = 1_000_000_000;

/// Now on `CLOCK_MONOTONIC`, in nanoseconds. The clock counts from a start (boot) that every process on the
/// machine shares, so a stamp taken in the server and one taken in a client compare directly (the latency
/// trace joins them). `std::time::Instant` reads the same clock but does not expose its value.
#[must_use]
pub fn monotonic_ns() -> u64 {
    let now = clock_gettime(ClockId::Monotonic);
    // Never negative: the clock counts up from boot.
    let secs = u64::try_from(now.tv_sec).unwrap_or(0);
    let nanos = u64::try_from(now.tv_nsec).unwrap_or(0);
    secs.saturating_mul(NANOS).saturating_add(nanos)
}

/// A moment's date and time of day where the user is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LocalTime {
    /// The year.
    pub year: i32,
    /// The month, 1 to 12.
    pub month: u8,
    /// The day of the month, from 1.
    pub day: u8,
    /// The hour, 0 to 23.
    pub hour: u8,
    /// The minute, 0 to 59.
    pub minute: u8,
}

/// `at` where the user is, or `None` when the C library cannot represent or convert it (before 1970 or beyond
/// `time_t`).
#[must_use]
pub fn local_time(at: SystemTime) -> Option<LocalTime> {
    local_time_seen(at, SystemTime::now())
}

/// [`local_time`] while the wall clock reads `now`.
fn local_time_seen(at: SystemTime, now: SystemTime) -> Option<LocalTime> {
    refresh_zone(now);
    let secs = at.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let tm = local_tm(nix::libc::time_t::try_from(secs).ok()?)?;
    Some(LocalTime {
        year: tm.tm_year.checked_add(1900)?,
        month: u8::try_from(tm.tm_mon + 1).ok()?,
        day: u8::try_from(tm.tm_mday).ok()?,
        hour: u8::try_from(tm.tm_hour).ok()?,
        minute: u8::try_from(tm.tm_min).ok()?,
    })
}

/// The first local midnight after `now`, or `None` when the time is outside what the C library can represent
/// (before 1970 or beyond `time_t`) or it cannot convert it.
///
/// "Midnight" is 00:00:00 local time on the next calendar day. On a day whose midnight is skipped by a daylight
/// saving change, it is the first instant of that day the C library reports.
#[must_use]
pub fn next_local_midnight(now: SystemTime) -> Option<SystemTime> {
    refresh_zone(SystemTime::now());
    let secs = now.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let t = nix::libc::time_t::try_from(secs).ok()?;
    let midnight = u64::try_from(mktime_next_midnight(t)?).ok()?;
    let at = UNIX_EPOCH + Duration::from_secs(midnight);
    (at > now).then_some(at)
}

/// Makes the C library look at the time zone again (`TZ`, or the system's zone file) in the first call of each minute of
/// the wall clock `now`: `localtime_r` alone keeps the zone the process started with.
#[allow(unsafe_code)]
fn refresh_zone(now: SystemTime) {
    /// The minute of the last look.
    static SEEN: AtomicU64 = AtomicU64::new(u64::MAX);
    let minute = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 60;
    if SEEN.swap(minute, Ordering::Relaxed) == minute {
        return;
    }
    // SAFETY: `tzset` takes no arguments. It reads the environment, which only an `unsafe` `set_var` changes, whose
    // caller promises that no other thread reads it then. The C library locks its zone data against the `localtime_r`
    // and `mktime` of other threads.
    unsafe { nix::libc::tzset() };
}

/// `localtime_r(t)`, in the zone [`refresh_zone`] last saw.
#[allow(unsafe_code)]
fn local_tm(t: nix::libc::time_t) -> Option<nix::libc::tm> {
    let mut tm = std::mem::MaybeUninit::<nix::libc::tm>::uninit();
    // SAFETY: `&t` is a valid `time_t` for the call, and `tm.as_mut_ptr()` points to writable storage for one
    // `tm`, which `localtime_r` fills in full when it returns non-null (it keeps no pointer to either argument).
    let filled = unsafe { nix::libc::localtime_r(&raw const t, tm.as_mut_ptr()) };
    if filled.is_null() {
        return None;
    }
    // SAFETY: `localtime_r` returned non-null, so it initialised every field of `tm`.
    Some(unsafe { tm.assume_init() })
}

/// `localtime_r(t)`, then `mktime` of the next day at 00:00:00 with daylight saving left to the C library.
#[allow(unsafe_code)]
fn mktime_next_midnight(t: nix::libc::time_t) -> Option<nix::libc::time_t> {
    let mut tm = local_tm(t)?;
    tm.tm_sec = 0;
    tm.tm_min = 0;
    tm.tm_hour = 0;
    tm.tm_mday += 1; // mktime normalises day 32 into the next month
    tm.tm_isdst = -1; // let mktime decide whether daylight saving applies at that midnight
    // SAFETY: `tm` is a fully initialised `tm` owned by this frame; `mktime` reads and normalises it in place and
    // keeps no pointer to it. Its `tm_zone` came from `localtime_r` and points to static C library storage.
    let at = unsafe { nix::libc::mktime(&raw mut tm) };
    (at != -1).then_some(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn monotonic_ns_counts_with_instant() {
        // `Instant` readings around each stamp bound it, however long the thread is descheduled between any two reads.
        let i0 = Instant::now();
        let s0 = monotonic_ns();
        let i1 = Instant::now();
        // The gap is the interval measured, not synchronisation: it makes the bounds wide enough to catch a stamp
        // that drops the nanoseconds.
        std::thread::sleep(Duration::from_millis(5));
        let i2 = Instant::now();
        let s1 = monotonic_ns();
        let i3 = Instant::now();
        let counted = Duration::from_nanos(s1 - s0);
        assert!(counted >= i2 - i1, "{counted:?} under {:?}", i2 - i1);
        assert!(counted <= i3 - i0, "{counted:?} over {:?}", i3 - i0);
    }

    /// A day with a daylight saving change is 25 hours long, so the next midnight is at most that far ahead.
    const LONGEST_DAY: Duration = Duration::from_hours(25);

    #[test]
    fn next_midnight_is_after_now_and_within_a_day() {
        let now = SystemTime::now();
        let mut last = None;
        // Now, and moments spread over the next week (7 h apart, so every hour of the day is hit at some point).
        for step in 0..24 {
            let at = now + Duration::from_secs(step * 7 * 3600);
            let midnight = next_local_midnight(at).expect("a midnight after now");
            assert!(midnight > at, "step {step}: midnight is after the moment");
            assert!(
                midnight.duration_since(at).expect("after") <= LONGEST_DAY,
                "step {step}: midnight is within a day"
            );
            // It is a fixed point: the next midnight from just before it is itself.
            let just_before = midnight - Duration::from_secs(1);
            assert_eq!(
                next_local_midnight(just_before),
                Some(midnight),
                "step {step}"
            );
            if let Some(prev) = last {
                assert!(
                    midnight >= prev,
                    "step {step}: midnights never go backwards"
                );
            }
            last = Some(midnight);
        }
    }

    #[test]
    fn a_days_first_moment_is_its_midnight() {
        let now = SystemTime::now();
        for day in 0..24 {
            // About a fortnight apart, so on both sides of a daylight saving change where there is one.
            let at = now + Duration::from_hours(day * 15 * 24);
            let midnight = next_local_midnight(at).expect("a midnight");
            let first = local_time(midnight).expect("a local time");
            let last = local_time(midnight - Duration::from_secs(1)).expect("a local time");
            assert_ne!(first.day, last.day, "{first:?} {last:?}");
            // A zone that changes its clocks at midnight starts that day at 1:00.
            assert!(first.hour <= 1 && first.minute == 0, "{first:?}");
            assert_eq!(last.minute, 59, "{last:?}");
            assert!(
                (1..=12).contains(&first.month) && first.year > 2025,
                "{first:?}"
            );
        }
        assert_eq!(local_time(UNIX_EPOCH - Duration::from_secs(1)), None);
    }

    /// Whether this process is the one that `a_changed_zone_shows_within_a_minute` starts.
    const ZONE_CHILD: &str = "WITTY_TEST_ZONE_CHILD";

    /// In a process of its own: it changes the environment, which no other thread may read then.
    #[test]
    #[allow(unsafe_code)]
    fn a_changed_zone_shows_within_a_minute() {
        if std::env::var_os(ZONE_CHILD).is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "unix::time::tests::a_changed_zone_shows_within_a_minute",
                ])
                .args(["--test-threads", "1"])
                .env(ZONE_CHILD, "1")
                .env("TZ", "AAA0")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && stdout.contains("1 passed"),
                "{stdout}"
            );
            return;
        }
        let at = UNIX_EPOCH + Duration::from_hours(30 * 24);
        let hour = |now: u64| {
            local_time_seen(at, UNIX_EPOCH + Duration::from_secs(now))
                .unwrap()
                .hour
        };
        assert_eq!(hour(600), 0);
        // SAFETY: this process runs only this test, on one thread, so nothing reads the environment now.
        unsafe { std::env::set_var("TZ", "BBB-5") };
        assert_eq!(hour(659), 0, "the zone is read once a minute");
        assert_eq!(hour(660), 5);
    }

    #[test]
    fn times_before_1970_have_none() {
        assert_eq!(
            next_local_midnight(UNIX_EPOCH - Duration::from_secs(1)),
            None
        );
    }
}
