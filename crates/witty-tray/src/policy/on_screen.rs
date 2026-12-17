//! The notifications on screen and the shows still in flight: which service id belongs to which terminal, and
//! what is closed when a terminal's notifications are withdrawn.

use super::{NotifyAction, NotifyPolicy};
use witty_protocol::TerminalId;

impl NotifyPolicy {
    /// Records the service's `id` for a notification shown for `term`.
    ///
    /// Returns false when the terminal's notifications were withdrawn (looked at, ended, cleared) while this one
    /// was on its way: the caller closes it at once, and it is not tracked. Shows are reported in the order they
    /// were decided.
    pub fn shown(&mut self, term: TerminalId, id: u32) -> bool {
        self.settle(term);
        if let Some(d) = self.doomed.get_mut(&term) {
            *d -= 1;
            if *d == 0 {
                self.doomed.remove(&term);
            }
            return false;
        }
        self.on_screen.insert(id, term);
        true
    }

    /// Reports that a show for `term` was never made (the service failed or dropped it), in the order shows were
    /// decided.
    pub fn show_failed(&mut self, term: TerminalId) {
        self.settle(term);
        if let Some(d) = self.doomed.get_mut(&term) {
            *d -= 1;
            if *d == 0 {
                self.doomed.remove(&term);
            }
        }
    }

    /// One in-flight show of `term` is settled.
    fn settle(&mut self, term: TerminalId) {
        if let Some(n) = self.in_flight.get_mut(&term) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.in_flight.remove(&term);
            }
        }
    }

    /// Forgets a notification the service closed or the user dismissed.
    pub fn closed(&mut self, id: u32) {
        self.on_screen.remove(&id);
    }

    /// The terminal the notification `id` is about, if it is on screen.
    pub fn term_of(&self, id: u32) -> Option<TerminalId> {
        self.on_screen.get(&id).copied()
    }

    /// Closes every notification on screen; those still on their way are closed when they arrive
    /// ([`NotifyPolicy::shown`] returns false for them).
    pub fn clear_all(&mut self) -> Vec<NotifyAction> {
        self.doomed.clone_from(&self.in_flight);
        let mut ids: Vec<u32> = self.on_screen.drain().map(|(id, _)| id).collect();
        ids.sort_unstable();
        ids.into_iter().map(NotifyAction::Close).collect()
    }

    /// Forgets every notification on screen without closing it, and returns their ids, sorted: the server that
    /// issued them has been replaced, and they mean nothing to the one that replaced it (the caller may still
    /// close them at the server that issued them). Shows in flight are unaffected (they report their ids, from
    /// whichever server answered, when the worker has them).
    pub fn forget_on_screen(&mut self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.on_screen.drain().map(|(id, _)| id).collect();
        ids.sort_unstable();
        ids
    }

    /// Forgets every show still in flight: the service that would have reported them is gone. What was on
    /// screen is the caller's to close ([`NotifyPolicy::clear_all`]).
    pub fn abandon_in_flight(&mut self) {
        self.in_flight.clear();
        self.doomed.clear();
    }
}
