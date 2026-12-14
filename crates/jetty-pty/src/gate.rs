//! The pause gate a terminal's reader passes between batches (an upgrade's handoff, ADR-0037).
//!
//! The protocol between the caller of [`Gate::begin_pause`] and [`Gate::await_pause`] and the reader thread:
//! 1. The caller sets the flag, then wakes the reader's wait on the PTY (its `wake`), so an idle reader comes
//!    back to the gate instead of sleeping in `poll` until output comes (`begin_pause`, which returns at once).
//! 2. The reader checks the flag before each wait, that is after each batch: one atomic load, no lock. A batch in
//!    flight is parsed, routed and signalled whole first. Seeing the flag, the reader parks: under the gate's
//!    lock it marks itself parked, tells the caller and waits on a condition variable.
//! 3. The caller's `await_pause` returns once the reader is parked or has ended, or fails at its deadline, clearing
//!    the flag again so the terminal runs on as it was.
//! 4. [`Gate::resume`] clears the flag and wakes the parked reader, which goes back to waiting on the PTY. A wake
//!    the reader did not need (it was mid-batch when paused) only makes its next wait return at once.
//!
//! A parked reader holds nothing: no terminal lock, and no read in progress. What the program writes meanwhile
//! stays in the kernel's PTY buffer (and the program blocks once it is full), to be read once after the resume.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

/// How long an upgrade gives a reader to finish its batch and park: the bound a caller of
/// [`TerminalIo::await_pause`](jetty_term::ports::TerminalIo::await_pause) sets its deadline by.
pub const PAUSE_WAIT: Duration = Duration::from_secs(2);

/// Holds a terminal's reader between batches while the terminal is paused. Shared by the terminal's handle (which
/// pauses and resumes) and its reader thread (which passes it and ends).
pub(crate) struct Gate {
    /// Set while paused; the reader's hot path reads only this.
    paused: AtomicBool,
    /// Where the reader is, for the caller of `await_pause`.
    reader: Mutex<Reader>,
    /// Signalled when the reader parks or ends, and on resume.
    changed: Condvar,
}

/// Where the reader is, as the gate sees it.
#[derive(Default)]
struct Reader {
    /// Parked in [`Gate::pass`].
    parked: bool,
    /// Its loop returned: it reads nothing any more.
    ended: bool,
}

impl Gate {
    /// A gate, paused or not: a terminal taken over while its old server still runs starts paused.
    pub(crate) fn new(paused: bool) -> Self {
        Self {
            paused: AtomicBool::new(paused),
            reader: Mutex::new(Reader::default()),
            changed: Condvar::new(),
        }
    }

    /// Whether the terminal is paused: the reader's check before each wait.
    #[inline]
    pub(crate) fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// The reader's pass, before each wait: returns at once unless the terminal is paused, else parks until it is
    /// resumed.
    #[inline]
    pub(crate) fn pass(&self) {
        if self.is_paused() {
            self.park();
        }
    }

    #[cold]
    fn park(&self) {
        let mut reader = self.reader.lock();
        while self.is_paused() {
            reader.parked = true;
            self.changed.notify_all();
            self.changed.wait(&mut reader);
        }
        reader.parked = false;
    }

    /// The reader's loop returned: a pause no longer waits for it.
    pub(crate) fn end(&self) {
        self.reader.lock().ended = true;
        self.changed.notify_all();
    }

    /// Asks the reader to pause: sets the flag and calls `wake` to bring an idle reader back to the gate. Returns at
    /// once; [`await_pause`](Self::await_pause) waits for the park.
    pub(crate) fn begin_pause(&self, wake: impl FnOnce()) {
        {
            let _reader = self.reader.lock();
            self.paused.store(true, Ordering::SeqCst);
        }
        wake();
    }

    /// Waits until `deadline` for the reader asked by [`begin_pause`](Self::begin_pause) to park (or to have ended).
    /// `false` if it did not: the flag is cleared again, so the terminal runs on as it was.
    pub(crate) fn await_pause(&self, deadline: Instant) -> bool {
        let mut reader = self.reader.lock();
        while !(reader.parked || reader.ended) {
            if self.changed.wait_until(&mut reader, deadline).timed_out() {
                if reader.parked || reader.ended {
                    break;
                }
                self.paused.store(false, Ordering::SeqCst);
                self.changed.notify_all();
                return false;
            }
        }
        true
    }

    /// [`begin_pause`](Self::begin_pause), then [`await_pause`](Self::await_pause) for `bound`.
    #[cfg(test)]
    pub(crate) fn pause(&self, bound: Duration, wake: impl FnOnce()) -> bool {
        self.begin_pause(wake);
        self.await_pause(Instant::now() + bound)
    }

    /// Resumes the terminal: a parked reader goes back to reading. Harmless when not paused.
    pub(crate) fn resume(&self) {
        let _reader = self.reader.lock();
        self.paused.store(false, Ordering::SeqCst);
        self.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn a_gate_made_paused_parks_its_reader_until_resumed() {
        let gate = Gate::new(true);
        thread::scope(|s| {
            let reader = s.spawn(|| gate.pass());
            assert!(gate.pause(PAUSE_WAIT, || {}), "the reader parks");
            assert!(!reader.is_finished());
            gate.resume();
            reader.join().expect("the reader passes once resumed");
        });
        // Not paused, the gate lets the reader by at once.
        gate.pass();
    }

    #[test]
    fn a_pause_wakes_the_reader_and_a_second_returns_at_once() {
        let gate = &Gate::new(false);
        let wakes = AtomicUsize::new(0);
        thread::scope(|s| {
            let (woken_tx, woken) = crossbeam_channel::unbounded();
            // The reader waits until it is woken, as its wait on the PTY would, then comes to the gate.
            let reader = s.spawn(move || {
                woken.recv().expect("woken");
                gate.pass();
            });
            let parked = gate.pause(PAUSE_WAIT, || {
                wakes.fetch_add(1, Ordering::SeqCst);
                woken_tx.send(()).expect("the reader waits");
            });
            assert!(parked);
            assert!(gate.pause(PAUSE_WAIT, || {}), "already parked");
            gate.resume();
            reader.join().expect("the reader passes");
        });
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_reader_that_does_not_park_in_time_fails_the_pause_and_runs_on() {
        let gate = Gate::new(false);
        let bound = Duration::from_millis(20);
        let asked = Instant::now();
        assert!(!gate.pause(bound, || {}));
        assert!(asked.elapsed() >= bound);
        assert!(!gate.is_paused(), "the terminal runs on");
        gate.pass();
    }

    #[test]
    fn a_reader_that_ended_needs_no_park() {
        let gate = Gate::new(false);
        gate.end();
        assert!(gate.pause(PAUSE_WAIT, || {}));
        gate.resume();
    }
}
