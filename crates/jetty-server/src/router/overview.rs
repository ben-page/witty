//! Publishing the Overview: whether it may have changed since it was last
//! published, how often terminal output may publish it, and the warnings for
//! views cut at their caps (#123).
//!
//! Anything that changes what the Overview shows marks it stale: terminal
//! output [from output](Overview::mark_stale_from_output), anything else
//! [at once](Overview::mark_stale). The publish step at the end of each loop
//! turn takes the marks ([`take_stale`](Overview::take_stale)) and builds one
//! view for however many marks the turn made: at once for a mark at once; for
//! output, paced by a [`ViewPace`] as a window's view is (`paced_refresh`),
//! so a burst of output costs one Overview per interval. An Overview
//! published at once while one waits for its interval is that one, sent
//! early. It builds and sends nothing itself: the router does
//! (`Router::publish_overview`).

use std::time::{Duration, Instant};

use jetty_protocol::{MAX_OVERVIEW_TERMINALS, MAX_WORKSPACES};

use super::view_pace::{Offer, ViewCause, ViewPace};
use crate::view::CutWarning;

/// The Overview's publishing state.
pub(super) struct Overview {
    /// Something the Overview shows may have changed since it was last
    /// published, not by terminal output: published at the end of this turn.
    stale: bool,
    /// Terminal output may have changed something the Overview shows since
    /// it was last published: published within `pace`.
    stale_from_output: bool,
    /// How often an Overview caused by output may be published; its one key
    /// is the Overview.
    pace: ViewPace<()>,
    /// Logs once when the Overview is cut at its cap.
    cut: CutWarning,
    /// Logs once when the workspace list is cut at its cap.
    list_cut: CutWarning,
}

impl Overview {
    /// An Overview never published, which output may publish once per
    /// `pace`.
    pub(super) fn new(pace: Duration) -> Self {
        Self {
            stale: false,
            stale_from_output: false,
            pace: ViewPace::new(pace),
            cut: CutWarning::default(),
            list_cut: CutWarning::default(),
        }
    }

    /// Something the Overview shows may have changed: it is published at the
    /// end of this turn.
    pub(super) fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// Terminal output may have changed something the Overview shows: it is
    /// published at the end of this turn if its interval has ended, else
    /// when it ends.
    pub(super) fn mark_stale_from_output(&mut self) {
        self.stale_from_output = true;
    }

    /// Marks the Overview stale for a change `cause`d: from output, or at
    /// once.
    pub(super) fn mark_stale_by(&mut self, cause: ViewCause) {
        match cause {
            ViewCause::Output => self.mark_stale_from_output(),
            ViewCause::Immediate => self.mark_stale(),
        }
    }

    /// Whether the Overview is marked stale, at once or from output, without
    /// taking the marks.
    pub(super) fn is_stale(&self) -> bool {
        self.stale || self.stale_from_output
    }

    /// The publish step at `now`: whether to publish. The marks are taken,
    /// so the next publish waits for a new one or for the interval's end.
    /// A mark at once publishes; an Overview from output marked this turn or
    /// waiting goes with it, and its interval starts now (with none, the
    /// interval is left alone: a change not caused by output does not delay
    /// the next output's Overview). Without one, a mark from output
    /// publishes if its interval has ended, else waits; one waiting
    /// publishes once its interval ends.
    pub(super) fn take_stale(&mut self, now: Instant) -> bool {
        let at_once = std::mem::take(&mut self.stale);
        let from_output = std::mem::take(&mut self.stale_from_output);
        if at_once {
            if from_output || self.pace.is_pending(()) {
                self.pace.sent((), now);
            }
            return true;
        }
        if from_output && self.pace.offer((), now) == Offer::SendNow {
            return true;
        }
        self.pace.take_due((), now)
    }

    /// A client asked for the state at once (`Sync`): an Overview from
    /// output, marked or waiting for its interval, is marked to publish at
    /// once. Whether there was one.
    pub(super) fn hurry(&mut self) -> bool {
        let waiting = self.stale_from_output || self.pace.is_pending(());
        self.stale |= waiting;
        waiting
    }

    /// When the router must wake to publish the Overview waiting for its
    /// interval; `None` when none waits.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.pace.deadline()
    }

    /// Notes whether the Overview just built was cut at its cap; whether this
    /// call logged.
    pub(super) fn note_overview_cut(&mut self, cut: bool) -> bool {
        self.cut.note(cut, "overview", MAX_OVERVIEW_TERMINALS)
    }

    /// No one receives the Overview any more: its cut warning is re-armed, so the next Overview built cut, for a
    /// new subscriber, warns again even if the cut never ended while no one watched.
    pub(super) fn unwatched(&mut self) {
        self.cut = CutWarning::default();
    }

    /// Notes whether the workspace list just built was cut at its cap;
    /// whether this call logged.
    pub(super) fn note_workspaces_cut(&mut self, cut: bool) -> bool {
        self.list_cut.note(cut, "workspace list", MAX_WORKSPACES)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::Overview;

    /// The interval the tests pace by.
    const PACE: Duration = Duration::from_millis(16);

    fn overview() -> Overview {
        Overview::new(PACE)
    }

    /// `ms` milliseconds after a fixed start.
    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_new_overview_is_not_stale() {
        let mut o = overview();
        assert!(!o.is_stale());
        assert!(!o.take_stale(Instant::now()));
        assert_eq!(o.deadline(), None);
    }

    #[test]
    fn marking_stale_twice_publishes_once() {
        let now = Instant::now();
        let mut o = overview();
        o.mark_stale();
        o.mark_stale();
        assert!(o.is_stale());
        assert!(o.take_stale(now), "the turn's publish");
        assert!(!o.is_stale());
        assert!(!o.take_stale(now), "nothing marked since");
    }

    #[test]
    fn reading_the_mark_does_not_take_it() {
        let mut o = overview();
        o.mark_stale();
        o.mark_stale_from_output();
        assert!(o.is_stale());
        assert!(o.is_stale());
        assert!(o.take_stale(Instant::now()));
    }

    /// Output's first mark publishes; one inside the interval waits for its end.
    #[test]
    fn output_publishes_once_per_interval() {
        let start = Instant::now();
        let mut o = overview();
        o.mark_stale_from_output();
        assert!(o.take_stale(at(start, 0)), "the first mark");
        o.mark_stale_from_output();
        assert!(o.is_stale(), "the mark, for the needs-you count");
        assert!(!o.take_stale(at(start, 1)), "a mark inside the interval");
        assert!(!o.is_stale(), "the mark waits in the pace, not as a mark");
        assert_eq!(o.deadline(), Some(at(start, 16)));
        assert!(!o.take_stale(at(start, 15)));
        assert!(o.take_stale(at(start, 16)), "the interval's end");
        assert_eq!(o.deadline(), None);
        assert!(!o.take_stale(at(start, 40)), "nothing marked since");
    }

    /// A mark at once while output's Overview waits publishes it early: nothing is left for the interval's end, and
    /// the next output waits a full interval from then.
    #[test]
    fn a_mark_at_once_publishes_a_waiting_overview_early() {
        let start = Instant::now();
        let mut o = overview();
        o.mark_stale_from_output();
        assert!(o.take_stale(at(start, 0)));
        o.mark_stale_from_output();
        assert!(!o.take_stale(at(start, 1)));
        o.mark_stale();
        assert!(o.take_stale(at(start, 5)), "the mark at once");
        assert_eq!(o.deadline(), None, "an Overview still waits");
        assert!(
            !o.take_stale(at(start, 16)),
            "a stale Overview at the interval's end"
        );
        o.mark_stale_from_output();
        assert!(
            !o.take_stale(at(start, 20)),
            "output inside the interval the early publish started"
        );
        assert_eq!(o.deadline(), Some(at(start, 21)));
    }

    /// A mark at once with nothing waiting leaves output's interval alone: output right after it still publishes.
    #[test]
    fn a_mark_at_once_with_nothing_waiting_does_not_delay_output() {
        let start = Instant::now();
        let mut o = overview();
        o.mark_stale();
        assert!(o.take_stale(at(start, 0)));
        o.mark_stale_from_output();
        assert!(
            o.take_stale(at(start, 1)),
            "output right after a mark at once"
        );
    }

    /// A `Sync`: a waiting Overview, or a mark from output, is marked to publish at once; with neither, nothing is.
    #[test]
    fn hurrying_publishes_only_what_output_left() {
        let start = Instant::now();
        let mut o = overview();
        assert!(!o.hurry(), "nothing to hurry");
        assert!(!o.take_stale(at(start, 0)));

        o.mark_stale_from_output();
        assert!(o.take_stale(at(start, 0)));
        o.mark_stale_from_output();
        assert!(!o.take_stale(at(start, 1)));
        assert!(o.hurry(), "the waiting Overview");
        assert!(o.take_stale(at(start, 2)));
        assert_eq!(o.deadline(), None);

        o.mark_stale_from_output();
        assert!(o.hurry(), "a mark from output");
        assert!(o.take_stale(at(start, 3)));
    }

    /// The Overview is built only while someone receives it, so a cut that ends unwatched is never seen to end:
    /// going unwatched re-arms the warning.
    #[test]
    fn an_unwatched_overview_warns_again_when_cut_again() {
        let mut o = overview();
        assert!(o.note_overview_cut(true), "the first Overview cut warns");
        o.unwatched();
        assert!(
            o.note_overview_cut(true),
            "a cut after going unwatched warns again"
        );
    }

    #[test]
    fn the_two_cut_warnings_are_independent() {
        let mut o = overview();
        assert!(o.note_overview_cut(true), "the first Overview cut warns");
        assert!(
            o.note_workspaces_cut(true),
            "a cut Overview does not silence the workspace list"
        );
        assert!(!o.note_overview_cut(true), "a cut that lasts warns once");
        assert!(!o.note_workspaces_cut(true));
        assert!(!o.note_workspaces_cut(false));
        assert!(
            !o.note_overview_cut(true),
            "a fitting workspace list does not re-arm the Overview's"
        );
        assert!(o.note_workspaces_cut(true), "a new cut after a fit warns");
    }
}
