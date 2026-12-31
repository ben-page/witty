//! The stored answers about messages, from one server to the next: what a yes is still worth, and changes that were never
//! finished (ADR-0022, ADR-0037).

use std::path::Path;
use std::time::Instant;

use witty_core::messaging::AgentProcess;
use witty_core::{AdapterId, AskedAgain};

use super::consent::read_settings;
use super::{HostThread, Registered};
use crate::service::LastSave;

impl HostThread {
    /// The stored answers are this server's from now on. A yes counts only if it still fits, and nothing of Witty's is
    /// there if it does not. Nothing is asked before the server knows which agents there are.
    pub(super) fn take_answers(&mut self, last: LastSave) {
        if self.messages.answers.are_used() {
            tracing::warn!("the answers about agent messages are taken already");
            return;
        }
        let by = self.messages.answers.take();
        let is_last = match last {
            LastSave::Any => true,
            LastSave::By(old) => old.is_some() && by == old,
        };
        let adapters = self.adapters.clone();
        let mut doubted = false;
        for a in &adapters {
            if !self.messages.on(&a.id) {
                continue;
            }
            let why = if !is_last {
                AskedAgain::MaybeOff
            } else if !self.still_fits(a) {
                AskedAgain::Changed
            } else {
                continue;
            };
            tracing::info!(adapter = %a.id, ?why, "messages are off until the user says yes again");
            self.messages.answers.doubt_for(&a.id, why);
            doubted = true;
        }
        let missed = self.messages.answers.take_missed();
        // The next server must not count them either. If nothing could be read, that is tried again with the save.
        if (doubted || !is_last || !missed.is_empty())
            && let Err(e) = self.messages.answers.save(Instant::now())
        {
            tracing::warn!(error = %e, "that messages are off until a new yes is not saved yet");
        }
        self.announce_messaging();
        for a in adapters.iter().filter(|a| missed.contains(&a.id)) {
            self.notice(format!(
                "Messages for {} were not turned on, because Witty was upgraded. Turn them on again on the Messages \
                 page of the Overview.",
                a.name
            ));
        }
        for a in &adapters {
            self.report_restarts(&a.id);
        }
        // Takes away what the changes that were not finished may have left.
        for a in &adapters {
            if self.is_unfinished(&a.id) {
                self.messages.undo_next(&a.id);
                self.go_on(&a.id);
            }
        }
        self.offer_messages(None);
    }

    /// Whether what was set up for `a` is what would be set up today, as far as Witty can tell without a command.
    fn still_fits(&self, a: &Registered) -> bool {
        let Some(setup) = self.setup_of(a, None) else {
            return false;
        };
        let answer = self.messages.answer(&a.id);
        let set_up = answer.and_then(|a| a.set_up.as_ref());
        set_up == Some(&setup.plan.entry)
            && setup.plan.settings.as_ref().is_none_or(|s| {
                read_settings(Path::new(&s.path))
                    .is_ok_and(|(current, _)| setup.is_in_settings(current.as_deref()))
            })
    }

    fn is_unfinished(&self, id: &AdapterId) -> bool {
        self.messages.answer(id).is_some_and(|a| a.changing)
    }

    /// An agent of `id` was opened. Its `PATH` has its program, which the server's need not have: a change that could not
    /// be finished is tried once more, unless something else is done about it.
    pub(super) fn finish_change_with(&mut self, id: &AdapterId) {
        if self.is_unfinished(id)
            && self.newest_process(id).is_some()
            && !self.messages.tried.contains(id)
            && self.messages.undo_next(id)
        {
            self.messages.tried.insert(id.clone());
            self.go_on(id);
        }
    }

    /// Changes were held up for an upgrade that did not happen.
    pub(super) fn go_on_with_setups(&mut self) {
        for a in self.adapters.clone() {
            self.go_on(&a.id);
        }
        self.offer_messages(None);
    }

    /// Saves the answers for the server that takes over from this process, `own`, and never again. Whether that worked.
    pub(super) fn leave_answers(&mut self, own: Option<AgentProcess>) -> bool {
        if !self.messages.answers.are_used() {
            return false;
        }
        // This server's windows are on their way: the next one tells the user.
        let missed = self.messages.drop_waiting();
        let saved = self.messages.answers.leave(own, missed);
        if let Err(e) = &saved {
            tracing::warn!(error = %e, "the last answers about agent messages are not saved");
        }
        saved.is_ok()
    }
}
