//! The status engines of the live terminals: one per terminal, with what
//! the poll last saw of it and its notification flood guard. Times are
//! durations since the server started; the board reads no clock.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use witty_core::{Status, StatusEngine, StatusInput, StatusThresholds, Tab, TerminalId, loudest};
use witty_term::ports::TerminalIo;

use crate::output_activity::OutputActivity;

/// At most this many notifications per terminal per `Intervals::notify_window` leave
/// the server (to its window and the tray helper); the rest are dropped
/// so a program printing them in a loop cannot overflow a queue and
/// get its window or the helper dropped.
const NOTIFY_LIMIT: usize = 10;

// The batch hands the router at most this many notifications between two reads
// (ADR-0019); fewer than the guard lets through would hide a burst's tail.
const _: () = assert!(
    witty_term::MAX_BATCH_NOTIFICATIONS >= NOTIFY_LIMIT,
    "witty-term's batch must keep at least the router's NOTIFY_LIMIT notifications"
);

/// One terminal's status and what the poll last saw of it.
struct Slot {
    engine: StatusEngine,
    /// The output count at the last sample.
    output_seen: u64,
    /// Whether the shell owned the foreground at the last sample; `None`
    /// before the first.
    fg_shell: Option<bool>,
    /// When the notifications forwarded in the last `Intervals::notify_window` went out.
    notified: VecDeque<Duration>,
    /// Notifications the guard dropped, for the log.
    dropped: u64,
    /// The terminal runs a launch's command, not a shell.
    command: bool,
}

/// The status engines of the live terminals. Times are durations since the
/// server started.
pub(crate) struct StatusBoard {
    thresholds: StatusThresholds,
    slots: HashMap<TerminalId, Slot>,
}

impl StatusBoard {
    /// A board whose engines use `thresholds`.
    pub(crate) fn new(thresholds: StatusThresholds) -> Self {
        Self {
            thresholds,
            slots: HashMap::new(),
        }
    }

    /// Replaces the time limits of every engine, present and future.
    pub(crate) fn set_thresholds(&mut self, thresholds: StatusThresholds) {
        self.thresholds = thresholds;
        for s in self.slots.values_mut() {
            s.engine.set_thresholds(thresholds);
        }
    }

    /// Gives terminal `t` an engine, hidden until a window shows it.
    pub(crate) fn register(&mut self, t: TerminalId, now: Duration) {
        let mut engine = StatusEngine::new(self.thresholds);
        engine.apply(StatusInput::Visible(false), now);
        self.slots.insert(
            t,
            Slot {
                engine,
                output_seen: 0,
                fg_shell: None,
                notified: VecDeque::new(),
                dropped: 0,
                command: false,
            },
        );
    }

    /// Terminal `t` runs a launch's command rather than a shell: the login
    /// shell `exec`s it, keeping the shell's pid, so its foreground pid is
    /// the shell's for life, yet a program owns it.
    pub(crate) fn mark_command(&mut self, t: TerminalId) {
        if let Some(s) = self.slots.get_mut(&t) {
            s.command = true;
        }
    }

    /// Whether `t` runs a launch's command ([`mark_command`](Self::mark_command)).
    pub(crate) fn runs_command(&self, t: TerminalId) -> bool {
        self.slots.get(&t).is_some_and(|s| s.command)
    }

    /// Whether the shell owns `t`'s foreground when its foreground process
    /// group is `pid`: never for a terminal that runs a launch's command, else
    /// when `pid` is the shell's own, and no program replaced the shell.
    ///
    /// A program started with `exec` keeps the shell's pid. It takes two facts
    /// to see one: a command the shell marked has not ended, and the process
    /// is no shell by name (`h.shell_replaced()`). The mark alone would count
    /// `exec zsh`, whose command never ends; the name alone, a shell Witty
    /// does not know. The name is read only while such a command runs, so a
    /// terminal at its prompt costs no read.
    pub(crate) fn shell_owns(&self, t: TerminalId, pid: Option<u32>, h: &dyn TerminalIo) -> bool {
        !self.runs_command(t)
            && pid == Some(h.shell_pid())
            && !(self.command_running(t) && h.shell_replaced())
    }

    /// Whether a command `t`'s shell marked has not ended ([`StatusEngine::command_running`]).
    fn command_running(&self, t: TerminalId) -> bool {
        self.slots
            .get(&t)
            .is_some_and(|s| s.engine.command_running())
    }

    /// Forgets terminal `t`.
    pub(crate) fn forget(&mut self, t: TerminalId) {
        self.slots.remove(&t);
    }

    /// Applies `input` to `t`'s engine. True when its status, message or
    /// title changed; false for a terminal not on the board.
    pub(crate) fn apply(&mut self, t: TerminalId, input: StatusInput, now: Duration) -> bool {
        self.slots
            .get_mut(&t)
            .is_some_and(|s| s.engine.apply(input, now))
    }

    /// One poll sample of `t`: output since the last sample becomes one
    /// `Output`, however much arrived, and the foreground becomes
    /// `ForegroundShell`. A program in the foreground is reported on every
    /// sample, because a command's start mark can reach the router after the
    /// poll first saw its program; the shell only on its return, so the
    /// poll alone does not drop a status printed at the prompt. With shell
    /// integration the next prompt mark turns a Done or Error record into a
    /// result and drops an Idle, Working or Blocked one (`StatusEngine`). True when `t`'s status, message or title
    /// changed.
    pub(crate) fn sample(
        &mut self,
        t: TerminalId,
        activity: &OutputActivity,
        fg_shell: bool,
        now: Duration,
    ) -> bool {
        let mut changed = self.sample_output(t, activity, now);
        let Some(s) = self.slots.get_mut(&t) else {
            return false;
        };
        if !fg_shell || s.fg_shell == Some(false) {
            changed |= s.engine.apply(StatusInput::ForegroundShell(fg_shell), now);
        }
        s.fg_shell = Some(fg_shell);
        changed
    }

    /// The recognised program in front of `t` has left, and now the shell has the foreground (`fg_shell`) or another
    /// program does. The shell started that one, so it was back in between, whether or not a poll saw it: what its
    /// return ends, ends here. True when `t`'s status, message or title changed.
    pub(crate) fn program_left(&mut self, t: TerminalId, fg_shell: bool, now: Duration) -> bool {
        let Some(s) = self.slots.get_mut(&t) else {
            return false;
        };
        let mut changed = s.engine.apply(StatusInput::ForegroundShell(true), now);
        changed |= s.engine.apply(StatusInput::Prompt(None), now);
        if !fg_shell {
            changed |= s.engine.apply(StatusInput::ForegroundShell(false), now);
        }
        // Told already, so the next sample must not drop what is said until then.
        s.fg_shell = Some(fg_shell);
        changed
    }

    /// The output half of [`sample`](Self::sample): output since the last
    /// sample becomes one `Output` at `now`, however much arrived. Nothing
    /// else is sampled: not the foreground, not the timers. True when `t`'s
    /// status, message or title changed.
    pub(crate) fn sample_output(
        &mut self,
        t: TerminalId,
        activity: &OutputActivity,
        now: Duration,
    ) -> bool {
        let Some(s) = self.slots.get_mut(&t) else {
            return false;
        };
        activity.changed_since(t, &mut s.output_seen) && s.engine.apply(StatusInput::Output, now)
    }

    /// Lets every engine's due timers fire; returns the terminals whose
    /// status, message or title changed.
    pub(crate) fn tick_all(&mut self, now: Duration) -> Vec<TerminalId> {
        self.slots
            .iter_mut()
            .filter_map(|(t, s)| s.engine.tick(now).then_some(*t))
            .collect()
    }

    /// When the earliest engine timer is due, if any is pending.
    pub(crate) fn next_deadline(&self) -> Option<Duration> {
        self.slots
            .values()
            .filter_map(|s| s.engine.next_deadline())
            .min()
    }

    /// The progress bar for this terminal, if a program supplied one.
    pub(crate) fn progress(&self, t: TerminalId) -> Option<witty_core::Progress> {
        self.slots.get(&t)?.engine.progress()
    }

    /// The status is idle for a terminal not on the board.
    pub(crate) fn status(&self, t: TerminalId) -> Status {
        self.slots
            .get(&t)
            .map_or(Status::Idle, |s| s.engine.status())
    }

    /// Whether the program in front of `t` says that it is idle ([`StatusEngine::reported`]), whatever
    /// [`status`](Self::status) shows: that counts an agent as a command that has run for long.
    pub(crate) fn says_idle(&self, t: TerminalId) -> bool {
        self.slots
            .get(&t)
            .is_some_and(|s| s.engine.reported() == Some(Status::Idle))
    }

    /// Every terminal on the board, with its status.
    pub(crate) fn statuses(&self) -> impl Iterator<Item = (TerminalId, Status)> + '_ {
        self.slots.iter().map(|(t, s)| (*t, s.engine.status()))
    }

    /// The message shown with `t`'s status, if any.
    pub(crate) fn message(&self, t: TerminalId) -> Option<&str> {
        self.slots.get(&t).and_then(|s| s.engine.message())
    }

    /// The loudest of `tab`'s terminals' own statuses (spec §5.2). The
    /// scratch terminal is in no tab. What a view shows also counts an agent
    /// that asks (`view::tab_status`).
    pub(crate) fn tab_status(&self, tab: &Tab) -> Status {
        loudest(tab.terminals().into_iter().map(|t| self.status(t)))
    }

    /// `t`'s status app (`StatusEngine::app`), if a record names one.
    pub(crate) fn app(&self, t: TerminalId) -> Option<&str> {
        self.slots.get(&t).and_then(|s| s.engine.app())
    }

    /// `t`'s root status record's title (`StatusEngine::title`), if any.
    pub(crate) fn title(&self, t: TerminalId) -> Option<&str> {
        self.slots.get(&t).and_then(|s| s.engine.title())
    }

    /// Whether the shell owned `t`'s foreground at the last poll (the sample
    /// [`shell_in_foreground`](Self::shell_in_foreground) answers from); `None`
    /// before the first sample.
    pub(crate) fn sampled_shell_foreground(&self, t: TerminalId) -> Option<bool> {
        self.slots.get(&t).and_then(|s| s.fg_shell)
    }

    /// Whether the shell owns `t`'s foreground: the last poll's sample when there is one (one ioctl per terminal
    /// per poll), else asked of `h` now. What a busy flag goes by (`Router::running`); a held command's answer
    /// also needs [`shell_owns_now`](Self::shell_owns_now), so it is never typed into a program started since the
    /// last poll.
    pub(crate) fn shell_in_foreground(&self, t: TerminalId, h: &dyn TerminalIo) -> bool {
        self.sampled_shell_foreground(t)
            .unwrap_or_else(|| self.shell_owns_now(t, h))
    }

    /// Whether the shell owns `t`'s foreground, asked of `h` now (one ioctl, and the name when
    /// [`shell_owns`](Self::shell_owns) needs it), whatever the last poll sampled.
    pub(crate) fn shell_owns_now(&self, t: TerminalId, h: &dyn TerminalIo) -> bool {
        self.shell_owns(t, h.foreground_pid(), h)
    }

    /// Whether a notification from `t` at `now` may go to its window: at
    /// most [`NOTIFY_LIMIT`] per `Intervals::notify_window`. A refused one is
    /// counted and logged at `debug`.
    pub(crate) fn allow_notification(
        &mut self,
        t: TerminalId,
        now: Duration,
        window: Duration,
    ) -> bool {
        let Some(s) = self.slots.get_mut(&t) else {
            return false;
        };
        while s
            .notified
            .front()
            .is_some_and(|at| now.saturating_sub(*at) >= window)
        {
            s.notified.pop_front();
        }
        if s.notified.len() >= NOTIFY_LIMIT {
            s.dropped += 1;
            tracing::debug!(
                terminal = t.get(),
                dropped = s.dropped,
                "notification flood: dropped a terminal notification"
            );
            return false;
        }
        s.notified.push_back(now);
        true
    }
}

/// Tells the engines that a connection now shows `new` instead of `old`. A
/// terminal it stops showing stays visible while `elsewhere` says another
/// connection shows it: a window (a tab moved between windows may be shown
/// by its new window first) or a preview. Returns the terminals whose status,
/// message or title changed, each once (a due timer fires on the way): the
/// caller tells the views that show them.
pub(super) fn publish_visibility(
    status: &mut StatusBoard,
    elsewhere: impl Fn(TerminalId) -> bool,
    (old, new): (&[TerminalId], &[TerminalId]),
    now: Duration,
) -> Vec<TerminalId> {
    let hidden = old
        .iter()
        .filter(|t| !new.contains(t) && !elsewhere(**t))
        .map(|t| (*t, false));
    let shown = new.iter().filter(|t| !old.contains(t)).map(|t| (*t, true));
    let mut changed = Vec::new();
    for (t, visible) in hidden.chain(shown) {
        if status.apply(t, StatusInput::Visible(visible), now) && !changed.contains(&t) {
            changed.push(t);
        }
    }
    changed
}

#[cfg(test)]
mod tests;
