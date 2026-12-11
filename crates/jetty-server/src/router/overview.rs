//! Publishing the Overview: whether it may have changed since it was last
//! published, and the warnings for views cut at their caps (#123).
//!
//! Anything that changes what the Overview shows marks it
//! [`stale`](Overview::mark_stale); the publish step at the end of each loop
//! turn takes the mark ([`take_stale`](Overview::take_stale)) and builds one
//! view for however many marks the turn made. It builds and sends nothing
//! itself: the router does (`Router::publish_overview`).

use jetty_protocol::{MAX_OVERVIEW_TERMINALS, MAX_WORKSPACES};

use crate::view::CutWarning;

/// The Overview's publishing state.
#[derive(Default)]
pub(super) struct Overview {
    /// Something the Overview shows may have changed since it was last
    /// published.
    stale: bool,
    /// Logs once when the Overview is cut at its cap.
    cut: CutWarning,
    /// Logs once when the workspace list is cut at its cap.
    list_cut: CutWarning,
}

impl Overview {
    /// Something the Overview shows may have changed: it is published at the
    /// end of this turn.
    pub(super) fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// Whether the Overview is marked stale, without taking the mark.
    pub(super) fn is_stale(&self) -> bool {
        self.stale
    }

    /// The publish step: whether the Overview was marked stale; the mark is
    /// taken, so the next publish waits for a new one.
    pub(super) fn take_stale(&mut self) -> bool {
        std::mem::take(&mut self.stale)
    }

    /// Notes whether the Overview just built was cut at its cap; whether this
    /// call logged.
    pub(super) fn note_overview_cut(&mut self, cut: bool) -> bool {
        self.cut.note(cut, "overview", MAX_OVERVIEW_TERMINALS)
    }

    /// Notes whether the workspace list just built was cut at its cap;
    /// whether this call logged.
    pub(super) fn note_workspaces_cut(&mut self, cut: bool) -> bool {
        self.list_cut.note(cut, "workspace list", MAX_WORKSPACES)
    }
}

#[cfg(test)]
mod tests {
    use super::Overview;

    #[test]
    fn a_new_overview_is_not_stale() {
        let mut o = Overview::default();
        assert!(!o.is_stale());
        assert!(!o.take_stale());
    }

    #[test]
    fn marking_stale_twice_publishes_once() {
        let mut o = Overview::default();
        o.mark_stale();
        o.mark_stale();
        assert!(o.is_stale());
        assert!(o.take_stale(), "the turn's publish");
        assert!(!o.is_stale());
        assert!(!o.take_stale(), "nothing marked since");
    }

    #[test]
    fn reading_the_mark_does_not_take_it() {
        let mut o = Overview::default();
        o.mark_stale();
        assert!(o.is_stale());
        assert!(o.is_stale());
        assert!(o.take_stale());
    }

    #[test]
    fn the_two_cut_warnings_are_independent() {
        let mut o = Overview::default();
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
