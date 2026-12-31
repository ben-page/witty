//! What goes on for each kind of agent about messages (ADR-0022): at most one thread that changes its configuration,
//! and what waits for the end of that.
//!
//! What the user says meanwhile waits here, and the latest of it wins; a "no" is stored at once. Nothing begins while
//! the user is asked about the kind: a removal beside the question would change what it shows.

use std::sync::atomic::Ordering;

use witty_core::{AdapterId, MessagingAnswer, MessagingChange, WindowId};

use super::messaging_consent::{Messages, Question};
use super::messaging_gate::Pass;
use super::messaging_setup::Setup;

/// What runs for a kind of agent, and what waits for it.
#[derive(Default)]
pub(super) struct Kind {
    pub(super) job: Option<Job>,
    /// What Witty added is to go, once nothing runs: the user turned messages off, or a change was not finished.
    pub(super) undo: Option<Removal>,
    /// What the job before that removal was started with, if there was one: the agent that it ran for may have closed.
    pub(super) used: Option<Setup>,
    /// What the user wants after that.
    pub(super) then: Option<Then>,
    /// What the server was told last of what is being done.
    told: Option<MessagingChange>,
}

pub(super) enum Then {
    /// To be asked, in this window.
    Ask(WindowId),
    /// What this question showed: they said yes to it.
    On(Box<Question>),
}

pub(super) struct Job {
    /// Its thread's end counts for this one only.
    pub(super) number: u64,
    pub(super) doing: Doing,
    pub(super) setup: Setup,
    /// Until what follows from its end has begun.
    pub(super) pass: Pass,
}

/// What a job's thread does.
pub(super) enum Doing {
    On {
        /// The answer before.
        before: Option<MessagingAnswer>,
        /// The removal that the yes took the place of. It is due again if nothing comes of the yes.
        undo: Option<Removal>,
    },
    Off(Removal),
    /// Messages are on, and what follows is not done yet.
    After,
}

/// What a removal follows from, which decides what the user is told of its end.
pub(super) enum Removal {
    /// The user turned messages off: they are told what is left.
    Asked,
    /// This kept messages from being turned on: they are told why, and what is left.
    Failed(String),
    /// A server before this one did not finish a change, or could not: they are told once.
    Unfinished,
}

impl Kind {
    pub(super) fn is_quiet(&self) -> bool {
        self.job.is_none() && self.undo.is_none() && self.then.is_none()
    }

    pub(super) fn doing(&self) -> Option<&Doing> {
        self.job.as_ref().map(|j| &j.doing)
    }
}

impl Messages {
    /// What is being done for `id`, as far as the user is concerned. What waits for their answer to a question is not.
    fn change(&self, id: &AdapterId) -> Option<MessagingChange> {
        let kind = self.kinds.get(id)?;
        let undoes = match kind.doing() {
            Some(Doing::Off(_)) => true,
            Some(_) => kind.undo.is_some(),
            None => kind.undo.is_some() && !self.is_asking(id),
        };
        if matches!(kind.then, Some(Then::On(_))) {
            Some(MessagingChange::TurningOn)
        } else if undoes {
            Some(MessagingChange::TurningOff)
        } else {
            matches!(kind.doing(), Some(Doing::On { .. })).then_some(MessagingChange::TurningOn)
        }
    }

    /// The same, for the server to be told.
    pub(super) fn tell_change(&mut self, id: &AdapterId) -> Option<MessagingChange> {
        let change = self.change(id);
        if let Some(kind) = self.kinds.get_mut(id) {
            kind.told = change;
        }
        change
    }

    /// Whether something else is being done for `id` than the server was told.
    pub(super) fn is_change_news(&self, id: &AdapterId) -> bool {
        self.change(id) != self.kinds.get(id).and_then(|k| k.told)
    }

    pub(super) fn kind(&mut self, id: &AdapterId) -> &mut Kind {
        self.kinds.entry(id.clone()).or_default()
    }

    /// Whether anything runs or waits for any kind.
    pub(super) fn is_working(&self) -> bool {
        !self.kinds.values().all(Kind::is_quiet)
    }

    /// Whether what follows turning messages on for `id` still runs.
    pub(super) fn is_reloading(&self, id: &AdapterId) -> bool {
        let doing = self.kinds.get(id).and_then(Kind::doing);
        matches!(doing, Some(Doing::After))
    }

    /// The host ends: nothing more is started.
    pub(super) fn cancel(&mut self) {
        for job in self.kinds.values().filter_map(|k| k.job.as_ref()) {
            job.setup.cancelled.store(true, Ordering::Relaxed);
        }
    }

    /// The user wants to be asked about `id` in `window`. Whether that waits: for something that runs, or because they
    /// said yes already.
    pub(super) fn ask_later(&mut self, id: &AdapterId, window: WindowId) -> bool {
        let is_asking = self.is_asking(id);
        let kind = self.kind(id);
        let turning_on = matches!(kind.then, Some(Then::On(_)))
            || (matches!(kind.doing(), Some(Doing::On { .. } | Doing::After))
                && kind.undo.is_none());
        if turning_on {
            return true;
        }
        // One that waits for the answer to a question does not hold up the next.
        let waits = kind.job.is_some() || (kind.undo.is_some() && !is_asking);
        if waits {
            kind.then = Some(Then::Ask(window));
        }
        waits
    }

    /// The user said yes to `question`.
    pub(super) fn turn_on_next(&mut self, id: &AdapterId, question: Question) {
        self.kind(id).then = Some(Then::On(Box::new(question)));
    }

    /// The user said no. `left`: something of Witty's can be there, and goes next.
    pub(super) fn turn_off_next(&mut self, id: &AdapterId, left: bool) {
        let kind = self.kind(id);
        kind.then = None;
        match &mut kind.job {
            Some(Job {
                doing: Doing::Off(removal),
                ..
            }) => {
                if matches!(removal, Removal::Unfinished) {
                    *removal = Removal::Asked;
                }
            }
            Some(job) => {
                job.setup.cancelled.store(true, Ordering::Relaxed);
                kind.undo = Some(Removal::Asked);
            }
            None if left => kind.undo = Some(Removal::Asked),
            None => {}
        }
    }

    /// What Witty added for `id` is there from an earlier change, and goes next. Whether that is news.
    pub(super) fn undo_next(&mut self, id: &AdapterId) -> bool {
        let kind = self.kind(id);
        let is_new = kind.job.is_none() && kind.undo.is_none();
        if is_new {
            kind.undo = Some(Removal::Unfinished);
        }
        is_new
    }

    /// Takes the yeses that waited for the end of an upgrade: the kinds they are about.
    pub(super) fn drop_waiting(&mut self) -> Vec<AdapterId> {
        let waiting = self.kinds.iter_mut().filter_map(|(id, k)| {
            let on = k.then.take_if(|t| matches!(t, Then::On(_)));
            on.map(|_| id.clone())
        });
        waiting.collect()
    }
}
