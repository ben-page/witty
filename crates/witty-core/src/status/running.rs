//! The command a shell mark started: how long it has run, and what its end shows.

use std::time::Duration;

use super::{Status, StatusThresholds};
use crate::program::Prompt;

#[derive(Clone, Copy, Debug)]
pub(super) struct RunningCommand {
    started: Duration,
    /// When the current non-shell foreground spell's long-running count began: the command's
    /// start for the first program it sees, the program's own start after the shell's return or
    /// a prompt. `None` while the shell or an interactive prompt is in the foreground.
    counting_from: Option<Duration>,
    /// The shell has had the foreground back since the command started.
    shell_returned: bool,
    /// It has run long enough, with a program in the foreground, to count as working.
    working: bool,
    ending: Ending,
}

/// What a running command's end shows.
#[derive(Clone, Copy, Debug)]
enum Ending {
    /// Nothing: it has not counted as working.
    Nothing,
    /// Done or Failed: it counted as working at some point.
    Result,
    /// Its program is, or was until the shell's return, an interactive prompt that started at
    /// `since`: Failed for the prompt's `failure_exit` after `long_running`, else nothing.
    Prompt { prompt: Prompt, since: Duration },
}

impl RunningCommand {
    pub(super) fn new(started: Duration) -> Self {
        Self {
            started,
            counting_from: None,
            shell_returned: false,
            working: false,
            ending: Ending::Nothing,
        }
    }

    pub(super) fn working(&self) -> bool {
        self.working
    }

    pub(super) fn expire(&mut self, now: Duration, t: &StatusThresholds) {
        if let Some(from) = self.counting_from
            && now >= from + t.long_running
        {
            self.working = true;
            self.ending = Ending::Result;
        }
    }

    pub(super) fn next_deadline(&self, t: &StatusThresholds) -> Option<Duration> {
        self.counting_from
            .filter(|_| !self.working)
            .map(|from| from + t.long_running)
    }

    pub(super) fn shell_returned(&mut self) {
        self.working = false;
        self.counting_from = None;
        self.shell_returned = true;
    }

    /// A program that is not known to be a prompt is in front.
    pub(super) fn program_in_front(&mut self, now: Duration) {
        // A prompt ended when the shell returned: this is the command's next program.
        if matches!(self.ending, Ending::Prompt { .. }) {
            self.ending = Ending::Nothing;
        }
        self.counting_from.get_or_insert(if self.shell_returned {
            now
        } else {
            self.started
        });
    }

    /// The program in front is `prompt`: its running time is not work.
    pub(super) fn prompt_in_front(&mut self, prompt: Prompt) {
        let since = match self.ending {
            Ending::Prompt { since, .. } => since,
            Ending::Nothing | Ending::Result => self.counting_from.unwrap_or(self.started),
        };
        self.ending = Ending::Prompt { prompt, since };
        self.counting_from = None;
        self.working = false;
    }

    /// Another program took the prompt's place in front.
    pub(super) fn prompt_gone(&mut self, now: Duration) {
        self.ending = Ending::Nothing;
        self.counting_from = Some(now);
    }

    /// The status its end at `now` with `exit` gives.
    pub(super) fn result(
        &self,
        exit: Option<i32>,
        now: Duration,
        t: &StatusThresholds,
    ) -> Option<Status> {
        match self.ending {
            Ending::Nothing => None,
            Ending::Result => Some(match exit {
                Some(code) if code != 0 => Status::Failed,
                _ => Status::Done,
            }),
            Ending::Prompt { prompt, since } => {
                let failed = exit.is_some() && exit == prompt.failure_exit;
                (failed && now >= since + t.long_running).then_some(Status::Failed)
            }
        }
    }
}
