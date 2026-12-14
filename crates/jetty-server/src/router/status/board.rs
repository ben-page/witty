//! The status engines of the live terminals: one per terminal, with what
//! the poll last saw of it and its notification flood guard. Times are
//! durations since the server started; the board reads no clock.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use jetty_core::{Status, StatusEngine, StatusInput, StatusThresholds, Tab, TerminalId, loudest};
use jetty_term::ports::TerminalIo;

use crate::output_activity::OutputActivity;

/// At most this many notifications per terminal per `Intervals::notify_window` leave
/// the server (to its window and the tray helper); the rest are dropped
/// so a program printing them in a loop cannot overflow a queue and
/// get its window or the helper dropped.
const NOTIFY_LIMIT: usize = 10;

// The batch hands the router at most this many notifications between two reads
// (ADR-0019); fewer than the guard lets through would hide a burst's tail.
const _: () = assert!(
    jetty_term::MAX_BATCH_NOTIFICATIONS >= NOTIFY_LIMIT,
    "jetty-term's batch must keep at least the router's NOTIFY_LIMIT notifications"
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
    /// group is `pid` and its shell is `shell_pid`: never for a terminal that
    /// runs a launch's command, else when the two are the same.
    pub(crate) fn shell_owns(&self, t: TerminalId, pid: Option<u32>, shell_pid: u32) -> bool {
        !self.runs_command(t) && pid == Some(shell_pid)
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

    /// `t`'s status; idle for a terminal not on the board.
    pub(crate) fn status(&self, t: TerminalId) -> Status {
        self.slots
            .get(&t)
            .map_or(Status::Idle, |s| s.engine.status())
    }

    /// The terminals on the board whose status is Needs you.
    pub(crate) fn needs_you(&self) -> impl Iterator<Item = TerminalId> + '_ {
        self.slots
            .iter()
            .filter(|(_, s)| s.engine.status() == Status::NeedsYou)
            .map(|(t, _)| *t)
    }

    /// The message shown with `t`'s status, if any.
    pub(crate) fn message(&self, t: TerminalId) -> Option<&str> {
        self.slots.get(&t).and_then(|s| s.engine.message())
    }

    /// A tab's status: the loudest of its terminals' (spec §5.2). The
    /// scratch terminal is in no tab.
    pub(crate) fn tab_status(&self, tab: &Tab) -> Status {
        loudest(tab.layout.terminals().into_iter().map(|t| self.status(t)))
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
    /// per poll), else asked of `h` now. What a busy flag means by "no program runs"; a held command's answer
    /// also needs [`shell_owns_now`](Self::shell_owns_now), so it is never typed into a program started since the
    /// last poll.
    pub(crate) fn shell_in_foreground(&self, t: TerminalId, h: &dyn TerminalIo) -> bool {
        self.sampled_shell_foreground(t)
            .unwrap_or_else(|| self.shell_owns_now(t, h))
    }

    /// Whether the shell owns `t`'s foreground, asked of `h` now (one ioctl), whatever the last poll sampled.
    pub(crate) fn shell_owns_now(&self, t: TerminalId, h: &dyn TerminalIo) -> bool {
        self.shell_owns(t, h.foreground_pid(), h.shell_pid())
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
mod tests {
    use super::*;
    use jetty_core::{Layout, ReportState, SplitDir, StatusReport, TabId};

    fn report(state: ReportState) -> StatusInput {
        StatusInput::Report(StatusReport {
            state,
            id: None,
            app: None,
            title: None,
            msg: None,
        })
    }

    #[test]
    fn tab_status_is_loudest_terminal() {
        let (a, b) = (TerminalId::from(1), TerminalId::from(2));
        let mut board = StatusBoard::new(StatusThresholds::default());
        board.register(a, Duration::ZERO);
        board.register(b, Duration::ZERO);
        let mut layout = Layout::leaf(a);
        assert!(layout.split(a, SplitDir::Right, b));
        let tab = Tab {
            id: TabId::from(1),
            layout,
            focused: a,
            custom_title: None,
        };
        assert_eq!(board.tab_status(&tab), Status::Idle);
        assert!(board.apply(a, report(ReportState::Working), Duration::ZERO));
        assert_eq!(board.tab_status(&tab), Status::Working);
        assert!(board.apply(b, report(ReportState::Done), Duration::ZERO));
        assert_eq!(board.status(a), Status::Working);
        assert_eq!(board.status(b), Status::Done);
        assert_eq!(board.tab_status(&tab), Status::Done);
    }

    #[test]
    fn a_terminal_shown_elsewhere_stays_visible() {
        let t = TerminalId::from(1);
        let mut board = StatusBoard::new(StatusThresholds::default());
        board.register(t, Duration::ZERO);
        let now = Duration::ZERO;
        publish_visibility(&mut board, |_| false, (&[], &[t]), now);
        // It leaves this connection, but a preview (or another window) shows it.
        publish_visibility(&mut board, |_| true, (&[t], &[]), now);
        board.apply(t, StatusInput::Output, now);
        assert_eq!(board.status(t), Status::Idle, "still visible");
        // Shown nowhere else: hidden, so output is new.
        publish_visibility(&mut board, |_| true, (&[], &[t]), now);
        publish_visibility(&mut board, |_| false, (&[t], &[]), now);
        board.apply(t, StatusInput::Output, now);
        assert_eq!(board.status(t), Status::NewOutput);
    }

    /// State as `statuses_count_from_the_epoch` (`tracker.rs`): a program in
    /// front, output from 0 s to 3 s, so the quiet timer is due at 33 s.
    #[test]
    fn publishing_visibility_returns_the_terminals_a_due_timer_changed() {
        let secs = Duration::from_secs;
        let mut board = StatusBoard::new(StatusThresholds::default());
        let (t, both, unchanged) = (
            TerminalId::from(1),
            TerminalId::from(2),
            TerminalId::from(3),
        );
        for id in [t, both] {
            board.register(id, Duration::ZERO);
            board.apply(id, StatusInput::ForegroundShell(false), Duration::ZERO);
            for s in 0..=3 {
                board.apply(id, StatusInput::Output, secs(s));
            }
            assert_eq!(board.status(id), Status::NewOutput, "hidden, so new");
        }
        // Already shown: publishing it shown again changes nothing.
        board.register(unchanged, Duration::ZERO);
        publish_visibility(&mut board, |_| false, (&[], &[unchanged]), secs(1));

        let changed = publish_visibility(
            &mut board,
            |_| false,
            (&[both], &[t, both, unchanged]),
            secs(40),
        );
        assert_eq!(changed, [t], "only the terminal whose timer fired");
        assert_eq!(board.status(t), Status::GoneQuiet);
        assert_eq!(
            board.status(both),
            Status::NewOutput,
            "in both sets: not applied"
        );
        assert_eq!(board.status(unchanged), Status::Idle);
    }

    #[test]
    fn output_flood_sets_new_output_once() {
        let t = TerminalId::from(1);
        let activity = OutputActivity::default();
        activity.register(t);
        let mut board = StatusBoard::new(StatusThresholds::default());
        // A new terminal is hidden until a window shows it.
        board.register(t, Duration::ZERO);
        let mut changes = 0;
        for round in 1..=3_u64 {
            if round == 2 {
                for _ in 0..10_000 {
                    activity.bump(t);
                }
            }
            let now = Duration::from_millis(500 * round);
            if board.sample(t, &activity, true, now) {
                changes += 1;
            }
            changes += board.tick_all(now).len();
        }
        assert_eq!(changes, 1);
        assert_eq!(board.status(t), Status::NewOutput);
    }

    #[test]
    fn a_command_terminal_never_has_the_shell_in_front() {
        let (shell, command) = (TerminalId::from(1), TerminalId::from(2));
        let mut board = StatusBoard::new(StatusThresholds::default());
        board.register(shell, Duration::ZERO);
        board.register(command, Duration::ZERO);
        board.mark_command(command);
        assert!(board.shell_owns(shell, Some(10), 10));
        assert!(!board.shell_owns(shell, Some(11), 10));
        assert!(!board.shell_owns(shell, None, 10));
        assert!(
            !board.shell_owns(command, Some(10), 10),
            "exec kept the pid"
        );
        assert!(board.runs_command(command));
        assert!(!board.runs_command(shell));
    }
}
