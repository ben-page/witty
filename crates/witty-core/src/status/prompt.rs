//! The rule for an interactive prompt in front, such as ssh or a database client: it is work only
//! while it prints.

use std::time::Duration;

use super::{Burst, Status, StatusThresholds};
use crate::program::Prompt;

/// The interactive prompt in front of a terminal, and what its output says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AtPrompt {
    pub(super) prompt: Prompt,
    activity: Activity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Activity {
    /// Not working; the burst, if any, is not yet long enough to count.
    Idle(Option<Burst>),
    /// Output flowed for `long_running`; it last did at `last`.
    Working { last: Duration },
    /// It was working, then silent for `quiet_after`.
    GoneQuiet,
}

impl AtPrompt {
    /// `prompt` was recognised in front; its output counts from here.
    pub(super) fn new(prompt: Prompt) -> Self {
        Self {
            prompt,
            activity: Activity::Idle(None),
        }
    }

    pub(super) fn output(&mut self, now: Duration, t: &StatusThresholds) {
        self.activity = match self.activity {
            Activity::Idle(burst) => Activity::Idle(Some(Burst::extend(burst, now, t.busy_min))),
            Activity::Working { .. } => Activity::Working { last: now },
            Activity::GoneQuiet => Activity::Idle(Some(Burst::extend(None, now, t.busy_min))),
        };
    }

    /// Ends what the output so far says: the user typed, or the prompt's command ended.
    pub(super) fn rest(&mut self) {
        self.activity = Activity::Idle(None);
    }

    pub(super) fn expire(&mut self, now: Duration, t: &StatusThresholds) {
        if let Activity::Idle(Some(b)) = self.activity {
            // A burst that is over must not count later, when `long_running` is lowered.
            if now > b.last + t.busy_min {
                self.activity = Activity::Idle(None);
            } else if b.length() >= t.long_running {
                self.activity = Activity::Working { last: b.last };
            }
        }
        if let Activity::Working { last } = self.activity
            && now >= last + t.quiet_after
        {
            self.activity = Activity::GoneQuiet;
        }
    }

    pub(super) fn status(&self) -> Status {
        match self.activity {
            Activity::Idle(_) => Status::Idle,
            Activity::Working { .. } => Status::Working,
            Activity::GoneQuiet => Status::GoneQuiet,
        }
    }

    /// Between `set_thresholds` and the next tick, the moment can be past.
    pub(super) fn next_deadline(&self, t: &StatusThresholds) -> Option<Duration> {
        match self.activity {
            // Only output makes a burst longer, so one that is too short has no deadline. One that
            // is long enough is still idle only after `long_running` was lowered.
            Activity::Idle(burst) => burst
                .filter(|b| b.length() >= t.long_running)
                .map(|b| b.start + t.long_running),
            Activity::Working { last } => Some(last + t.quiet_after),
            Activity::GoneQuiet => None,
        }
    }
}
