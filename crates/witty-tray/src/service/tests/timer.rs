//! The fake timer the harness installs: the test decides when a pause's end wakes the loop.

use super::*;

/// The fake timer's ends: each deadline the loop arms, and the sender of the newest arm.
pub(super) struct TimerEnds {
    pub(super) timers: Receiver<Instant>,
    pub(super) newest: Arc<Mutex<Option<Sender<Instant>>>>,
}

/// A timer that fires only when the test says ([`Harness::fire`]), and its ends. Each arm is a rendezvous, so a
/// fire returns once the loop has taken the wake.
pub(super) fn fake_timer() -> (
    impl Fn(Instant) -> Receiver<Instant> + Send + 'static,
    TimerEnds,
) {
    let (timers_tx, timers) = unbounded();
    let newest = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&newest);
    let timer = move |deadline| {
        let (tx, rx) = bounded(0);
        // Kept before the arm is reported, so a fire after `next_timer` reaches this arm.
        *slot.lock().unwrap() = Some(tx);
        let _ = timers_tx.send(deadline);
        rx
    };
    (timer, TimerEnds { timers, newest })
}

impl Harness {
    /// The deadline of the next timer the loop arms; panics when it arms none.
    pub(super) fn next_timer(&self) -> Instant {
        self.timer.timers.recv_timeout(WAIT).expect("a timer")
    }

    /// Fires the newest timer at the clock's time, and returns whether the loop took the wake. A timer the loop has
    /// disarmed takes nothing: the fire is lost, as a dropped timer's would be, and this returns `false`.
    pub(super) fn fire(&self) -> bool {
        let newest = self.timer.newest.lock().unwrap().clone();
        newest.is_some_and(|tx| tx.send_timeout(*self.now.lock().unwrap(), WAIT).is_ok())
    }
}
