//! What is in front of each terminal: the router looks at the front program when the foreground changes, and keeps
//! where it works and how its prompt behaves until it leaves.
//!
//! [`Look`] decides when to look and when to stop, and reads nothing itself. [`Programs`] reads and recognises.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use witty_core::{CommandEvent, Model, ProgramFact, ProgramProvider, StatusInput, TerminalId};
use witty_term::TermEvent;
use witty_term::ports::TerminalIo;

use super::Router;
use super::status::StatusTracker;

#[cfg(test)]
mod tests;

/// A shell starts a program in two steps, so a look can come too early and find the shell's own name. Looks repeat
/// this long.
const START_WINDOW: Duration = Duration::from_secs(1);

/// The same for a launched command, which a login shell runs only after its startup files.
const LAUNCH_WINDOW: Duration = Duration::from_secs(30);

/// What the poll saw in front of a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Front {
    /// The foreground process.
    pid: u32,
    /// The shell has the foreground, at its prompt. A shell that becomes a program keeps its pid.
    shell: bool,
}

/// What one poll asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
struct Step {
    /// What was found has left: its place and its prompt go.
    left: bool,
    /// Read the front process now.
    read: bool,
}

/// When to look at the front process of one terminal.
#[derive(Debug, Default)]
struct Look {
    front: Option<Front>,
    state: State,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    /// Nothing to look for.
    #[default]
    Idle,
    /// Not recognised yet; no look after this time.
    Until(Instant),
    /// The front process is recognised.
    Found,
}

impl Look {
    /// What to do now that `front` is in front. A new one is looked at for `window`.
    fn poll(&mut self, front: Option<Front>, window: Duration, now: Instant) -> Step {
        let changed = self.front != front;
        let left = changed && self.state == State::Found;
        if changed {
            self.front = front;
            self.state = match front {
                Some(Front { shell: false, .. }) => State::Until(now + window),
                _ => State::Idle,
            };
        }
        let read = matches!(self.state, State::Until(end) if now <= end);
        Step { left, read }
    }

    /// The front process was recognised: no more looks until it leaves.
    fn found(&mut self) {
        self.state = State::Found;
    }

    /// The process that was recognised, while it is in front.
    fn found_pid(&self) -> Option<u32> {
        self.front
            .filter(|_| self.state == State::Found)
            .map(|f| f.pid)
    }
}

/// The recognised programs of the live terminals.
pub(super) struct Programs {
    providers: Vec<Box<dyn ProgramProvider>>,
    looks: HashMap<TerminalId, Look>,
}

impl Programs {
    pub(super) fn new(providers: Vec<Box<dyn ProgramProvider>>) -> Self {
        Self {
            providers,
            looks: HashMap::new(),
        }
    }

    /// One poll of terminal `t`, whose foreground process is `pid`: puts where it works in `model` and its prompt in
    /// `status`. True when either may have changed. Call after the poll's sample, because a prompt counts only once the
    /// status knows that a program is in front.
    ///
    /// Reads at most the name of the one front process, and its arguments only when a provider answers for that name
    /// ([`TerminalIo::foreground_command`]); nothing once it is recognised.
    pub(super) fn poll(
        &mut self,
        (t, h): (TerminalId, &dyn TerminalIo),
        (pid, shell): (Option<u32>, bool),
        (status, model): (&mut StatusTracker, &mut Model),
        now: Instant,
    ) -> bool {
        if self.providers.is_empty() {
            return false;
        }
        let window = if status.board().runs_command(t) {
            LAUNCH_WINDOW
        } else {
            START_WINDOW
        };
        let look = self.looks.entry(t).or_default();
        let step = look.poll(pid.map(|pid| Front { pid, shell }), window, now);
        let mut changed = false;
        if step.left {
            changed |= status.program_left(t, shell, now);
            changed |= model.set_place(t, None);
        }
        let fact = pid.filter(|_| step.read).and_then(|pid| {
            let wanted = |name: &str| self.providers.iter().any(|p| p.answers_for(name));
            let command = h.foreground_command(pid, &wanted)?;
            self.providers.iter().find_map(|p| p.recognise(&command))
        });
        if let Some(ProgramFact { place, prompt }) = fact {
            look.found();
            changed |= model.set_place(t, place);
            if prompt.is_some() {
                changed |= status.apply(t, StatusInput::Prompt(prompt), now);
            }
        }
        changed
    }

    /// The process recognised in terminal `t`, until a poll or a command mark tells that it has left.
    pub(super) fn found_pid(&self, t: TerminalId) -> Option<u32> {
        self.looks.get(&t).and_then(Look::found_pid)
    }

    /// Terminal `t` is gone, or its program is.
    pub(super) fn forget(&mut self, t: TerminalId) {
        self.looks.remove(&t);
    }
}

impl Router {
    /// Whether the recognised program of terminal `t` has left the front since the last poll. One ioctl, and only for a
    /// terminal with a recognised program.
    fn program_has_left(&self, t: TerminalId) -> bool {
        self.programs.found_pid(t).is_some_and(|found| {
            self.terminals.get(t).and_then(TerminalIo::foreground_pid) != Some(found)
        })
    }

    /// Whether command mark `ev` of terminal `t` says that its recognised program has left. A shell on the far side of
    /// ssh sends marks too, so it does only when another process is in front now.
    pub(super) fn mark_ends_program(&self, t: TerminalId, ev: &CommandEvent) -> bool {
        matches!(ev, CommandEvent::Prompt | CommandEvent::Finished(_)) && self.program_has_left(t)
    }

    /// Called before `ev` of terminal `t` is applied. What a program or a prompt says of itself comes from what is in
    /// front now, so a recognised program that has left goes first, and takes nothing of it along. True when that
    /// changed anything.
    pub(super) fn event_ends_program(&mut self, t: TerminalId, ev: &TermEvent) -> bool {
        matches!(
            ev,
            TermEvent::Title(_)
                | TermEvent::ResetTitle
                | TermEvent::Progress(_)
                | TermEvent::ProgramStatus(_)
                | TermEvent::Bell
                | TermEvent::Notification(_)
        ) && self.program_has_left(t)
            && self.program_left(t)
    }

    /// The recognised program of terminal `t` has left: its place and prompt go, and the next poll looks afresh, also
    /// at the same process brought back to the front. True when anything changed.
    pub(super) fn program_left(&mut self, t: TerminalId) -> bool {
        let shell = self
            .terminals
            .get(t)
            .is_some_and(|h| self.shell_owns(t, h.foreground_pid(), h));
        // The Overview shows each terminal's busy flag.
        if self.status.board().sampled_shell_foreground(t) != Some(shell) {
            self.overview.mark_stale_from_output();
        }
        self.programs.forget(t);
        let status = self.status.program_left(t, shell, self.now.at);
        self.model.set_place(t, None) | status
    }
}
