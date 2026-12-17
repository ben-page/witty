//! What a terminal's held handle carries for ops (`crate::term_op`): which window's ops may run on it, and the
//! router's calls that change that.

use std::sync::Arc;

use jetty_core::{TerminalId, WindowId};
use jetty_term::ports::TerminalIo;

use super::{Called, Terminals};
use crate::term_op::{OpTurn, TermAct, TermOp};

/// A terminal the router holds.
pub(super) struct HeldTerm {
    /// Shared, so an op can hold a `Weak` one; `leave_to_keeper` says why that is safe.
    pub(super) io: Arc<dyn TerminalIo>,
    /// Which window's ops may run on it.
    pub(super) turn: Arc<OpTurn>,
}

impl HeldTerm {
    /// A terminal no window has yet.
    pub(in crate::router) fn new(io: Box<dyn TerminalIo>) -> Self {
        Self {
            io: Arc::from(io),
            turn: Arc::default(),
        }
    }
}

impl Terminals {
    /// The op that does `act` to terminal `t` for window `w`, for `w`'s
    /// session to run (`crate::term_op`). Building it takes no terminal's
    /// lock; a panic in it is contained as in [`guarded`](Self::guarded).
    pub(in crate::router) fn op(
        &mut self,
        t: TerminalId,
        w: WindowId,
        act: TermAct,
    ) -> Called<TermOp> {
        let Some(HeldTerm { io, turn }) = self.terms.get(&t) else {
            return Called::Gone;
        };
        let (handle, turn) = (Arc::downgrade(io), Arc::clone(turn));
        let damage = Arc::clone(&self.damage);
        self.guarded(t, act.what(), |h| {
            TermOp::new(t, w, act, h.shared().clone(), handle, turn, damage)
        })
    }

    /// Window `w` has terminal `t` from now on ([`OpTurn::held_by`]).
    pub(in crate::router) fn held_by(&self, t: TerminalId, w: WindowId) {
        if let Some(h) = self.terms.get(&t) {
            h.turn.held_by(w);
        }
    }

    /// Every terminal's ops wait from now on ([`OpTurn::pause`]).
    pub(in crate::router) fn pause_ops(&self) {
        for h in self.terms.values() {
            h.turn.pause();
        }
    }

    /// Every terminal's ops may run again ([`OpTurn::resume`]). Those of one let go meanwhile need no resume: they are
    /// skipped, for want of its handle, before they ask.
    pub(in crate::router) fn resume_ops(&self) {
        for h in self.terms.values() {
            h.turn.resume();
        }
    }
}
