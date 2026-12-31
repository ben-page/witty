//! What is in front of each terminal: the router looks at the front program when the foreground changes, and keeps
//! where it works and how its prompt behaves until it leaves.
//!
//! [`Look`] decides when to look and when to stop, and reads nothing itself. [`Programs`] reads and recognises.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use witty_core::{
    CommandEvent, MarkKind, Model, ProgramFact, ProgramProvider, StatusInput, TerminalId,
};
use witty_term::TermEvent;
use witty_term::ports::TerminalIo;

use super::Router;
use super::status::StatusTracker;
use super::view_pace::ViewCause;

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

    /// Whether process `pid`, in front now, can still turn out to be a known program. `shells`: it is the shell's own
    /// process. When that is new in front, the shell is back.
    fn is_open(&self, pid: u32, shells: bool, now: Instant) -> bool {
        match self.front {
            Some(front) if front.pid == pid => {
                matches!(self.state, State::Until(end) if now <= end)
            }
            _ => !shells,
        }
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
    /// status knows that a program is in front. `found` is what [`recognise`](Self::recognise) just said of `pid`.
    ///
    /// Reads at most the name of the one front process, and its arguments only when a provider answers for that name
    /// ([`TerminalIo::foreground_command`]); nothing once it is recognised.
    pub(super) fn poll(
        &mut self,
        (t, h): (TerminalId, &dyn TerminalIo),
        (pid, shell): (Option<u32>, bool),
        found: Option<ProgramFact>,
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
        let front = pid.map(|pid| Front { pid, shell });
        let step = self.looks.entry(t).or_default().poll(front, window, now);
        let mut changed = false;
        if step.left {
            changed |= status.program_left(t, shell, now);
            changed |= model.set_place(t, None);
        }
        let fact = found.or_else(|| {
            let read = pid.filter(|_| step.read)?;
            self.recognise(h, read)
        });
        if let Some(ProgramFact { place, prompt }) = fact {
            self.looks.entry(t).or_default().found();
            changed |= model.set_place(t, place);
            if prompt.is_some() {
                changed |= status.apply(t, StatusInput::Prompt(prompt), now);
            }
        }
        changed
    }

    /// What a provider says of process `pid`, in front of `h`. Reads the process, and keeps nothing.
    fn recognise(&self, h: &dyn TerminalIo, pid: u32) -> Option<ProgramFact> {
        let wanted = |name: &str| self.providers.iter().any(|p| p.answers_for(name));
        let command = h.foreground_command(pid, &wanted)?;
        self.providers.iter().find_map(|p| p.recognise(&command))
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

/// What [`Router::before_event`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Before {
    /// The terminal's status or place may have changed.
    pub(super) changed: bool,
    /// The event led to the program in front being recognised.
    pub(super) found: bool,
}

impl Router {
    /// The foreground process of terminal `t`. One ioctl.
    pub(super) fn front_pid(&self, t: TerminalId) -> Option<u32> {
        self.terminals.get(t).and_then(TerminalIo::foreground_pid)
    }

    /// Whether command mark `ev` of terminal `t` says that its recognised program has left. A shell on the far side of
    /// ssh sends marks too, so it does only when another process is in front now. Asks only with a recognised program.
    pub(super) fn mark_ends_program(&self, t: TerminalId, ev: &CommandEvent) -> bool {
        matches!(ev, CommandEvent::Prompt | CommandEvent::Finished(_))
            && self
                .programs
                .found_pid(t)
                .is_some_and(|found| self.front_pid(t) != Some(found))
    }

    /// Called before `ev` of terminal `t` is applied, with the events `after` it. What a program or a prompt says of
    /// itself comes from what is in front now, so a recognised program that has left goes first, and takes nothing of
    /// it along. A title can also come before the poll has seen the program that set it, so that is looked for here.
    ///
    /// Asks once what is in front: for a title, and with a recognised program also for the other events.
    pub(super) fn before_event(
        &mut self,
        t: TerminalId,
        ev: &TermEvent,
        after: &[TermEvent],
    ) -> Before {
        let title = matches!(ev, TermEvent::Title(_) | TermEvent::ResetTitle);
        let found = self.programs.found_pid(t);
        let asks = match found {
            None => title && !self.programs.providers.is_empty(),
            Some(_) => {
                title
                    || matches!(
                        ev,
                        TermEvent::Progress(_)
                            | TermEvent::ProgramStatus(_)
                            | TermEvent::Bell
                            | TermEvent::Notification(_)
                    )
            }
        };
        let mut before = Before::default();
        if !asks {
            return before;
        }
        let pid = self.front_pid(t);
        if found.is_some() {
            if pid == found {
                return before;
            }
            before.changed = self.program_left(t, pid);
        }
        // A title before the mark of a command's start is from the shell that starts it.
        let starts = |ev: &TermEvent| matches!(ev, TermEvent::Shell(mark) if mark.kind == MarkKind::CommandStart);
        if title
            && !after.iter().any(starts)
            && let Some(changed) = pid.and_then(|pid| self.find_before_poll(t, pid))
        {
            before.changed |= changed;
            before.found = true;
        }
        before
    }

    /// Polls terminal `t` now if process `pid`, in front of it, is one to recognise: whether that changed anything.
    /// `None` when it isn't. Then nothing has changed, neither the status nor the time the poll has left to look.
    ///
    /// Reads nothing once the poll has stopped looking at `pid`. A program that has just replaced the shell is left to
    /// the poll: only its name tells it from the shell, and that would be read for every title of a shell function.
    fn find_before_poll(&mut self, t: TerminalId, pid: u32) -> Option<bool> {
        let h = self.terminals.get(t)?;
        let shells = pid == h.shell_pid() && !self.status.board().runs_command(t);
        let open = match self.programs.looks.get(&t) {
            Some(look) => look.is_open(pid, shells, self.now.at),
            None => !shells,
        };
        if !open || self.shell_owns(t, Some(pid), h) {
            return None;
        }
        let fact = self.programs.recognise(h, pid)?;
        Some(self.poll_front(t, (Some(pid), false), Some(fact), ViewCause::Output))
    }

    /// The recognised program of terminal `t` has left, and now `pid` is in front: its place and prompt go, and the
    /// next poll looks afresh, also at the same process brought back to the front. True when anything changed.
    pub(super) fn program_left(&mut self, t: TerminalId, pid: Option<u32>) -> bool {
        let shell = self
            .terminals
            .get(t)
            .is_some_and(|h| self.shell_owns(t, pid, h));
        // The Overview shows each terminal's busy flag.
        if self.status.board().sampled_shell_foreground(t) != Some(shell) {
            self.overview.mark_stale_from_output();
        }
        self.programs.forget(t);
        let status = self.status.program_left(t, shell, self.now.at);
        self.model.set_place(t, None) | status
    }
}
