//! The commands waiting to be typed at a reopened shell's first prompt
//! (see `rerun`).

use std::time::Instant;

use witty_core::TerminalId;

use super::Terminals;
use crate::router::rerun::{PendingInput, RerunStep};

impl Terminals {
    /// Terminal `t` waits to type `input` at its first prompt.
    pub(in crate::router) fn add_rerun(&mut self, t: TerminalId, input: PendingInput) {
        self.reruns.insert(t, input);
    }

    /// Terminal `t` showed a prompt at `now`: what its re-run, if it has
    /// one, does next.
    pub(in crate::router) fn rerun_prompt(
        &mut self,
        t: TerminalId,
        now: Instant,
    ) -> Option<RerunStep> {
        self.reruns.get_mut(&t).map(|p| p.prompt(now))
    }

    /// When the pending re-runs next need a look, at `now`.
    pub(in crate::router) fn next_rerun_wake(&self, now: Instant) -> Option<Instant> {
        self.reruns.values().map(|p| p.wake(now)).min()
    }

    /// Types each re-run due at `now` ([`PendingInput::service`]) and
    /// forgets it, and those whose terminal is gone; returns those whose
    /// shell showed no prompt in time, still pending.
    pub(in crate::router) fn service_reruns(&mut self, now: Instant) -> Vec<TerminalId> {
        let mut expired = Vec::new();
        let mut done = Vec::new();
        for (t, p) in &self.reruns {
            let Some(h) = self.get(*t) else {
                done.push(*t);
                continue;
            };
            match p.service(now, h) {
                RerunStep::Wait => {}
                RerunStep::Type => done.push(*t),
                RerunStep::Drop => expired.push(*t),
            }
        }
        for t in done {
            self.reruns.remove(&t);
        }
        expired
    }

    /// The live terminal with the lowest id whose re-run waits to be typed, if any.
    pub(in crate::router) fn first_rerun(&self) -> Option<TerminalId> {
        self.reruns
            .keys()
            .copied()
            .filter(|&t| self.contains(t))
            .min()
    }

    /// Forgets terminal `t`'s re-run, returning it.
    pub(in crate::router) fn take_rerun(&mut self, t: TerminalId) -> Option<PendingInput> {
        self.reruns.remove(&t)
    }
}
