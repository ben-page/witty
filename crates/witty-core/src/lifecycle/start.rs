//! What becomes of a terminal's start. A terminal reopened from Recently closed, or brought back by a restore from what
//! was saved about it (started again, or its program taken over), carries the session it came from ([`Origin`]) until
//! its start is known; a start that failed puts that session in Recently closed. For a terminal taken over, the
//! take-over is its start.

use super::{Effect, Model, push_unique};
use crate::ids::TerminalId;
use crate::model::Origin;
use crate::session::AgentSessionRef;
use crate::time::UnixSeconds;

impl Model {
    /// Terminal `t` started, or was taken over: the session it was reopened or restored from is forgotten, so nothing
    /// puts it back any more. A reopened shell without a re-run choice holds the agent's resume command for
    /// confirmation. A record with a running command already had its own question. Unknown `t`: nothing.
    pub fn start_known(
        &mut self,
        t: TerminalId,
        resume: impl FnOnce(&AgentSessionRef) -> Option<Vec<String>>,
    ) {
        checked!(self, {
            if let Some(info) = self.terminals.get_mut(&t)
                && let Some(Origin::Closed(record)) = info.origin.take().as_deref()
                && info.launched.is_empty()
                && record.last_command.is_none()
                && let Some(agent) = &record.agent
                && let Some(argv) = resume(agent)
            {
                info.held = crate::saved::resume_line(&argv);
            }
        });
    }

    /// Whether terminal `t` may start only in its folder: true while it carries the session it was reopened or restored
    /// from. A command or an agent's session belongs to the folder it ran in; started elsewhere, the terminal would run
    /// it there and use up the session. When the folder is missing the start fails instead, and the session goes to
    /// Recently closed ([`drop_unstarted`](Self::drop_unstarted)). Any other terminal, and an unknown one: false. Asked
    /// only for a program about to start: one to take over runs already.
    #[must_use]
    pub fn must_start_in_its_folder(&self, t: TerminalId) -> bool {
        self.goes_back_if_it_fails(t)
    }

    /// Whether terminal `t`, were its start to fail now, would put a session back in Recently closed
    /// ([`failed_at_start`](Self::failed_at_start)): true while it carries the session it was reopened or restored
    /// from. Any other terminal, and an unknown one: false.
    #[must_use]
    pub fn goes_back_if_it_fails(&self, t: TerminalId) -> bool {
        self.terminals.get(&t).is_some_and(|i| i.origin.is_some())
    }

    /// Ends terminal `t`, which never started (its spawn failed or was refused): removed from its layout, and its
    /// workspace retired if that was its last terminal, but never killed (there is no process). If it was reopened or
    /// restored and its start is not known ([`start_known`](Self::start_known)), the session it came from goes to
    /// Recently closed: a reopened record as it was, in its old place; a saved terminal as a new record closed at
    /// `now_unix`. Any other terminal is not recorded. `PersistRecentlyClosed` appears, once, only when a session went
    /// back or a retired workspace's scratch terminal was recorded. Unknown `t`: no effects.
    pub fn drop_unstarted(&mut self, t: TerminalId, now_unix: UnixSeconds) -> Vec<Effect> {
        checked!(self, {
            let mut fx = Vec::new();
            let origin = self.terminals.get_mut(&t).and_then(|i| i.origin.take());
            let put_back = origin.is_some();
            if let Some(origin) = origin {
                self.put_back(*origin, now_unix);
            }
            self.end_one(t, now_unix, false, false, &mut fx);
            if put_back {
                push_unique(&mut fx, Effect::PersistRecentlyClosed);
            }
            if fx.contains(&Effect::PersistRecentlyClosed) && self.terminals.is_empty() {
                fx.push(Effect::ServerMayExit);
            }
            fx
        })
    }

    /// The program of terminal `t` started and failed at once, or could not be taken over and was let go. If `t` was
    /// reopened or restored and its start is not known, its session goes back as in
    /// [`drop_unstarted`](Self::drop_unstarted), in place of a record of the failed program; else (one taken over that
    /// no saved terminal names, say) this is [`terminal_exited`](Self::terminal_exited).
    pub fn failed_at_start(&mut self, t: TerminalId, now_unix: UnixSeconds) -> Vec<Effect> {
        checked!(self, {
            if self.goes_back_if_it_fails(t) {
                self.drop_unstarted(t, now_unix)
            } else {
                self.terminal_exited(t, now_unix)
            }
        })
    }

    /// Puts the session `origin` names in Recently closed.
    pub(super) fn put_back(&mut self, origin: Origin, now_unix: UnixSeconds) {
        match origin {
            Origin::Closed(record) => self.recently.put_back(record),
            Origin::Saved(saved) => {
                let id = self.ids.next();
                self.recently.push(saved.closed_record(id, now_unix));
            }
        }
    }
}

#[cfg(test)]
mod tests;
