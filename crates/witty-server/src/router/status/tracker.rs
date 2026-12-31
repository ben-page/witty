//! The router's status state: the [`StatusBoard`], the clock it counts from
//! and the busy poll's schedule.
//!
//! The board's times are durations since the server started; this converts
//! the turn's `now` to them, so the router speaks only `Instant`s. It reads no
//! clock and sends nothing: the router passes the turn's `now`, samples the
//! terminals and publishes what changed. The next poll's time stays with the
//! loop (`Router::run`, `RouterHarness`), which waits on it; this says when it
//! is due and when the one after is.

use std::time::{Duration, Instant};

use witty_core::{StatusInput, StatusThresholds, TerminalId};

use super::board::{StatusBoard, publish_visibility};
use crate::output_activity::OutputActivity;

/// Busy polls between looks at the folders of terminals no window shows
/// (4 x 500 ms = 2 s).
const UNSHOWN_EVERY: u8 = 4;

/// Every live terminal's status, the clock it counts from, and the poll.
pub(in crate::router) struct StatusTracker {
    board: StatusBoard,
    /// When the server started: the board's clock counts from here.
    epoch: Instant,
    /// How often the status and busy poll runs (`Intervals::busy_poll`).
    busy_poll: Duration,
    /// Busy polls since the last look at unshown terminals' folders.
    unshown_polls: u8,
}

impl StatusTracker {
    /// A tracker whose clock starts at `epoch`, polling every `busy_poll`,
    /// with the default thresholds until [`set_thresholds`](Self::set_thresholds).
    pub(in crate::router) fn new(epoch: Instant, busy_poll: Duration) -> Self {
        Self {
            board: StatusBoard::new(StatusThresholds::default()),
            epoch,
            busy_poll,
            unshown_polls: 0,
        }
    }

    /// The board, to read statuses from.
    pub(in crate::router) fn board(&self) -> &StatusBoard {
        &self.board
    }

    /// `now` on the board's clock: time since the server started.
    fn since_start(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.epoch)
    }

    /// Replaces the time limits of every engine, present and future.
    pub(in crate::router) fn set_thresholds(&mut self, thresholds: StatusThresholds) {
        self.board.set_thresholds(thresholds);
    }

    /// Gives terminal `t` an engine at `now`, hidden until a window shows it.
    pub(in crate::router) fn register(&mut self, t: TerminalId, now: Instant) {
        let now = self.since_start(now);
        self.board.register(t, now);
    }

    /// Forgets terminal `t`.
    pub(in crate::router) fn forget(&mut self, t: TerminalId) {
        self.board.forget(t);
    }

    /// Terminal `t` runs a launch's command (`StatusBoard::mark_command`).
    pub(in crate::router) fn mark_command(&mut self, t: TerminalId) {
        self.board.mark_command(t);
    }

    /// Applies `input` to `t`'s engine at `now` (`StatusBoard::apply`).
    pub(in crate::router) fn apply(
        &mut self,
        t: TerminalId,
        input: StatusInput,
        now: Instant,
    ) -> bool {
        let now = self.since_start(now);
        self.board.apply(t, input, now)
    }

    /// One poll sample of `t` at `now` (`StatusBoard::sample`).
    pub(in crate::router) fn sample(
        &mut self,
        t: TerminalId,
        activity: &OutputActivity,
        fg_shell: bool,
        now: Instant,
    ) -> bool {
        let now = self.since_start(now);
        self.board.sample(t, activity, fg_shell, now)
    }

    /// The recognised program in front of `t` has left (`StatusBoard::program_left`).
    pub(in crate::router) fn program_left(
        &mut self,
        t: TerminalId,
        fg_shell: bool,
        now: Instant,
    ) -> bool {
        let now = self.since_start(now);
        self.board.program_left(t, fg_shell, now)
    }

    /// The output half of a sample of `t` at `now` (`StatusBoard::sample_output`).
    pub(in crate::router) fn sample_output(
        &mut self,
        t: TerminalId,
        activity: &OutputActivity,
        now: Instant,
    ) -> bool {
        let now = self.since_start(now);
        self.board.sample_output(t, activity, now)
    }

    /// Lets every engine's due timers fire at `now`; the terminals whose
    /// status, message or title changed.
    pub(in crate::router) fn tick_all(&mut self, now: Instant) -> Vec<TerminalId> {
        let now = self.since_start(now);
        self.board.tick_all(now)
    }

    /// Between polls: [`tick_all`](Self::tick_all) once a timer is due at
    /// `now` (its deadline is `now` or earlier); nothing before.
    pub(in crate::router) fn tick_due(&mut self, now: Instant) -> Vec<TerminalId> {
        let now = self.since_start(now);
        if self.board.next_deadline().is_some_and(|d| d <= now) {
            self.board.tick_all(now)
        } else {
            Vec::new()
        }
    }

    /// When the next status timer is due, if one is pending.
    pub(in crate::router) fn wake(&self) -> Option<Instant> {
        self.board.next_deadline().map(|d| self.epoch + d)
    }

    /// Whether a notification from `t` at `now` may leave the server
    /// (`StatusBoard::allow_notification`, over `window`).
    pub(in crate::router) fn allow_notification(
        &mut self,
        t: TerminalId,
        now: Instant,
        window: Duration,
    ) -> bool {
        let now = self.since_start(now);
        self.board.allow_notification(t, now, window)
    }

    /// A connection now shows `new` instead of `old`, at `now`
    /// (`publish_visibility`), which returns the terminals whose status,
    /// message or title changed.
    pub(in crate::router) fn publish_visibility(
        &mut self,
        elsewhere: impl Fn(TerminalId) -> bool,
        sets: (&[TerminalId], &[TerminalId]),
        now: Instant,
    ) -> Vec<TerminalId> {
        let now = self.since_start(now);
        publish_visibility(&mut self.board, elsewhere, sets, now)
    }

    /// When the poll after one at `now` is due: `busy_poll` later. The loop
    /// seeds its first `next_poll` with it, from the router's start.
    pub(in crate::router) fn next_poll_after(&self, now: Instant) -> Instant {
        now + self.busy_poll
    }

    /// The poll gate: `Some` with when the next poll is due when the one due
    /// at `next_poll` runs at `now` (`now` is `next_poll` or later); `None`
    /// before.
    pub(in crate::router) fn poll_due(&self, now: Instant, next_poll: Instant) -> Option<Instant> {
        (now >= next_poll).then(|| self.next_poll_after(now))
    }

    /// Called every poll: true every [`UNSHOWN_EVERY`]th call, when the
    /// folders of terminals no window shows are looked at.
    pub(in crate::router) fn unshown_due(&mut self) -> bool {
        self.unshown_polls += 1;
        if self.unshown_polls < UNSHOWN_EVERY {
            return false;
        }
        self.unshown_polls = 0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_core::Status;

    const POLL: Duration = Duration::from_millis(500);

    /// The instant just before `at`.
    fn before(at: Instant) -> Instant {
        at.checked_sub(Duration::from_nanos(1))
            .expect("an instant after the clock's start")
    }

    #[test]
    fn the_poll_runs_at_exactly_next_poll_and_schedules_the_next_from_now() {
        let epoch = Instant::now();
        let s = StatusTracker::new(epoch, POLL);
        let next = epoch + POLL;
        assert_eq!(s.poll_due(before(next), next), None, "just before");
        assert_eq!(s.poll_due(next, next), Some(next + POLL), "at exactly");
        let late = next + Duration::from_millis(120);
        assert_eq!(
            s.poll_due(late, next),
            Some(late + POLL),
            "a late poll counts the next from when it ran"
        );
    }

    #[test]
    fn the_next_poll_is_one_interval_after() {
        let epoch = Instant::now();
        let s = StatusTracker::new(epoch, POLL);
        assert_eq!(s.next_poll_after(epoch), epoch + POLL);
        let later = epoch + Duration::from_millis(120);
        assert_eq!(s.next_poll_after(later), later + POLL);
    }

    #[test]
    fn unshown_terminals_are_looked_at_every_fourth_poll() {
        let mut s = StatusTracker::new(Instant::now(), POLL);
        let due: Vec<bool> = (0..9).map(|_| s.unshown_due()).collect();
        assert_eq!(
            due,
            [false, false, false, true, false, false, false, true, false]
        );
    }

    #[test]
    fn statuses_count_from_the_epoch() {
        let epoch = Instant::now();
        let mut s = StatusTracker::new(epoch, POLL);
        let t = TerminalId::from(1);
        s.register(t, epoch);
        // A program in front, output from 0 s to 3 s: it goes quiet 30 s
        // after the last (`StatusThresholds::quiet_after`), at 33 s.
        let at = |secs| epoch + Duration::from_secs(secs);
        s.apply(t, StatusInput::ForegroundShell(false), at(0));
        for secs in 0..=3 {
            s.apply(t, StatusInput::Output, at(secs));
        }
        assert_eq!(
            s.board().status(t),
            Status::NewOutput,
            "hidden, so output is new"
        );
        assert_eq!(s.wake(), Some(at(33)));
        assert!(s.tick_due(before(at(33))).is_empty(), "not yet due");
        assert_eq!(s.wake(), Some(at(33)), "the timer is still pending");
        let _ = s.tick_due(at(33));
        assert_eq!(s.wake(), None, "the timer fired at its deadline");
    }

    #[test]
    fn a_forgotten_terminal_leaves_the_board() {
        let epoch = Instant::now();
        let mut s = StatusTracker::new(epoch, POLL);
        let t = TerminalId::from(1);
        s.register(t, epoch);
        s.mark_command(t);
        assert!(s.board().runs_command(t));
        s.forget(t);
        assert!(!s.board().runs_command(t));
        assert!(!s.apply(t, StatusInput::Bell, epoch));
    }
}
