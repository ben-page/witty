//! What terminals' readers report, as the router consumes it: their
//! pending events, the damage routed to the connections streaming them, and
//! their output counters.

use std::sync::Arc;

use jetty_core::TerminalId;
use jetty_term::TermEvent;

use super::Terminals;
use crate::client::{ClientLink, Shown};
use crate::damage::ClientDamage;
use crate::output_activity::OutputActivity;

impl Terminals {
    /// Takes the events terminal `t`'s slot holds, in arrival order. The
    /// slot's lock is held only for the take: the reader merges into a fresh
    /// slot while these are applied, and wakes the router again. Hand the
    /// emptied buffer back ([`reuse`](Self::reuse)); a panic before that only
    /// costs its capacity.
    pub(in crate::router) fn take_events(&mut self, t: TerminalId) -> Vec<TermEvent> {
        let mut events = std::mem::take(&mut self.taken);
        self.pending.take(t, &mut events);
        events
    }

    /// The buffer [`take_events`](Self::take_events) gave, emptied.
    pub(in crate::router) fn reuse(&mut self, events: Vec<TermEvent>) {
        self.taken = events;
    }

    /// Takes terminal `t`'s slot and drops what it held.
    pub(in crate::router) fn discard_events(&mut self, t: TerminalId) {
        self.pending.take(t, &mut self.taken);
        self.taken.clear();
    }

    /// Removes terminal `t`'s slot, at its exit.
    pub(in crate::router) fn forget_events(&mut self, t: TerminalId) {
        self.pending.remove(t);
    }

    /// Marks `t` dirty for every connection streaming it.
    pub(in crate::router) fn mark_damaged(&self, t: TerminalId) {
        self.damage.mark(t);
    }

    /// Tells connection `link`'s damage routing and session that it streams
    /// `new` instead of `old`: newly streamed terminals get a full update,
    /// then updates on damage. It consumes the damage of each except
    /// `preview_only` (see `crate::damage`). The damage map learns it before
    /// the session, so no damage is missed: the session treats newly shown
    /// terminals as fully dirty anyway.
    pub(in crate::router) fn stream(
        &self,
        link: &ClientLink,
        (old, new): (&[TerminalId], &[TerminalId]),
        preview_only: Option<TerminalId>,
    ) {
        self.damage.set_shown(&link.damage, old, new, preview_only);
        let shown = new
            .iter()
            .filter_map(|t| {
                self.get(*t).map(|h| Shown {
                    id: *t,
                    state: h.shared().clone(),
                })
            })
            .collect();
        link.out.show(shown);
    }

    /// A connection that streamed `streamed` is gone: its damage routing
    /// stops.
    pub(in crate::router) fn stop_streaming(
        &self,
        client: &Arc<ClientDamage>,
        streamed: &[TerminalId],
    ) {
        self.damage.set_shown(client, streamed, &[], None);
    }

    /// Terminal `t`'s output is counted from now on.
    pub(in crate::router) fn count_output(&self, t: TerminalId) {
        self.activity.register(t);
    }

    /// Terminal `t`'s output is no longer counted.
    pub(in crate::router) fn uncount_output(&self, t: TerminalId) {
        self.activity.forget(t);
    }

    /// The output counters, for the status poll.
    pub(in crate::router) fn activity(&self) -> &OutputActivity {
        &self.activity
    }
}
