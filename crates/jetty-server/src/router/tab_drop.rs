//! The tab dropped outside its window, offered to the other windows.
//!
//! A state machine: it holds the one offer and its deadline, and says who
//! may claim it and when it lapses. It reads no clock and sends nothing; the
//! router passes the turn's `now`, tells the windows and moves the tab.

use std::time::{Duration, Instant};

use jetty_core::{TabId, WindowId};

/// A tab dropped outside window `from`, offered until `deadline`.
struct Offer {
    tab: TabId,
    from: WindowId,
    deadline: Instant,
}

/// The pending tab drop, if any.
pub(super) struct TabDrop {
    /// How long an offer stays claimable.
    claim_window: Duration,
    /// The offer, replaced by the next.
    offer: Option<Offer>,
}

impl TabDrop {
    /// A tab drop whose offers stay claimable for `claim_window`.
    pub(super) fn new(claim_window: Duration) -> Self {
        Self {
            claim_window,
            offer: None,
        }
    }

    /// Offers `tab`, dropped outside window `from` at `now`, replacing any
    /// offer still pending.
    pub(super) fn offer(&mut self, tab: TabId, from: WindowId, now: Instant) {
        self.offer = Some(Offer {
            tab,
            from,
            deadline: now + self.claim_window,
        });
    }

    /// Window `w` claims `tab` at `now`: the source window if the claim
    /// counts (the offered tab, from a window other than the source, before
    /// the deadline), and the offer ends. Otherwise `None` and the offer
    /// stays.
    pub(super) fn claim(&mut self, w: WindowId, tab: TabId, now: Instant) -> Option<WindowId> {
        let offer = self.offer.as_ref()?;
        if offer.tab != tab || offer.from == w || now >= offer.deadline {
            return None;
        }
        self.offer.take().map(|o| o.from)
    }

    /// The offer whose deadline is `now` or earlier; it ends.
    pub(super) fn expired(&mut self, now: Instant) -> Option<(WindowId, TabId)> {
        if self.offer.as_ref().is_some_and(|o| now >= o.deadline) {
            return self.offer.take().map(|o| (o.from, o.tab));
        }
        None
    }

    /// Window `w` left: an offer from it ends.
    pub(super) fn cancel_from(&mut self, w: WindowId) {
        if self.offer.as_ref().is_some_and(|o| o.from == w) {
            self.offer = None;
        }
    }

    /// The pending offer's deadline, if any.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.offer.as_ref().map(|o| o.deadline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAIM: Duration = Duration::from_millis(300);

    fn tab(n: u64) -> TabId {
        TabId::from(n)
    }

    fn win(n: u64) -> WindowId {
        WindowId::from(n)
    }

    #[test]
    fn a_claim_at_the_deadline_is_refused() {
        let t0 = Instant::now();
        let mut d = TabDrop::new(CLAIM);
        d.offer(tab(1), win(1), t0);
        let at = t0 + CLAIM;
        let before = t0 + CLAIM / 2;
        assert_eq!(d.claim(win(2), tab(1), before), Some(win(1)));
        d.offer(tab(1), win(1), t0);
        assert_eq!(d.claim(win(2), tab(1), at), None);
        assert_eq!(d.expired(at), Some((win(1), tab(1))));
    }

    #[test]
    fn a_claim_by_the_source_or_for_another_tab_is_refused_and_keeps_the_offer() {
        let t0 = Instant::now();
        let mut d = TabDrop::new(CLAIM);
        d.offer(tab(1), win(1), t0);
        assert_eq!(d.claim(win(1), tab(1), t0), None);
        assert_eq!(d.claim(win(2), tab(2), t0), None);
        assert_eq!(d.deadline(), Some(t0 + CLAIM));
        assert_eq!(d.claim(win(2), tab(1), t0), Some(win(1)));
        assert_eq!(d.deadline(), None);
    }

    #[test]
    fn a_second_offer_replaces_the_first() {
        let t0 = Instant::now();
        let mut d = TabDrop::new(CLAIM);
        d.offer(tab(1), win(1), t0);
        d.offer(tab(2), win(3), t0 + CLAIM);
        assert_eq!(d.claim(win(2), tab(1), t0), None);
        assert_eq!(d.deadline(), Some(t0 + CLAIM + CLAIM));
        assert_eq!(d.expired(t0 + CLAIM + CLAIM), Some((win(3), tab(2))));
    }

    #[test]
    fn a_cancelled_offer_never_expires() {
        let t0 = Instant::now();
        let mut d = TabDrop::new(CLAIM);
        d.offer(tab(1), win(1), t0);
        d.cancel_from(win(2));
        assert!(d.deadline().is_some());
        d.cancel_from(win(1));
        assert_eq!(d.deadline(), None);
        assert_eq!(d.expired(t0 + CLAIM * 10), None);
    }
}
