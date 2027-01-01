//! The per-terminal status engine: from reports, command marks, output and focus signals to the
//! attention state shown on a tab. Pure: the caller passes `now` (time since server start).

use std::time::Duration;

use crate::command::CommandEvent;
use crate::program::Prompt;

mod prompt;
mod running;

use prompt::AtPrompt;
use running::RunningCommand;

/// The most status records one terminal keeps.
pub const MAX_RECORDS: usize = 64;

/// A terminal's attention state. Declaration order is loudness: greater is louder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    /// Nothing to show.
    #[default]
    Idle,
    /// Output arrived while the terminal was not visible.
    NewOutput,
    /// Something is running.
    Working,
    /// Output flowed, then stopped: the program may be waiting.
    GoneQuiet,
    /// Work finished.
    Done,
    /// Work failed.
    Failed,
    /// A program needs the user.
    NeedsYou,
}

/// The loudest of `it`; [`Status::Idle`] when empty.
pub fn loudest(it: impl IntoIterator<Item = Status>) -> Status {
    it.into_iter().max().unwrap_or_default()
}

/// The time limits the engine applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusThresholds {
    /// A foreground command running this long counts as working.
    pub long_running: Duration,
    /// Silence this long after a busy spell is "gone quiet".
    pub quiet_after: Duration,
    /// Output must have flowed this long before silence counts as "went quiet". A burst also
    /// ends at any pause longer than this; the next output starts a new burst.
    pub busy_min: Duration,
}

impl Default for StatusThresholds {
    fn default() -> Self {
        Self {
            long_running: Duration::from_secs(10),
            quiet_after: Duration::from_secs(30),
            busy_min: Duration::from_secs(2),
        }
    }
}

/// Terminal progress is independent of attention. A missing percentage
/// denotes progress whose extent is unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Running, possibly indeterminate.
    Running(Option<u8>),
    /// Paused.
    Paused(Option<u8>),
    /// Error.
    Error(Option<u8>),
}

/// The state a program reports (OSC 7501).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportState {
    /// Idle.
    Idle,
    /// Working.
    Working,
    /// Finished its work.
    Done,
    /// Blocked on the user.
    Blocked,
    /// Failed.
    Error,
    /// Remove the record (and its subtree).
    Clear,
}

/// A validated status report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusReport {
    /// Percentage for Working or Blocked, otherwise absent.
    pub progress: Option<u8>,
    /// The reported state.
    pub state: ReportState,
    /// The record id; `/` separates levels. `None` is the root record.
    pub id: Option<String>,
    /// The program's name.
    pub app: Option<String>,
    /// The program's title for this terminal.
    pub title: Option<String>,
    /// A short message.
    pub msg: Option<String>,
}

impl StatusReport {
    /// Whether this report, arriving after `older`, makes `older` redundant: the engine keys
    /// records by id and replaces one wholesale, so a newer report for the same id leaves
    /// nothing of an older one, provided both are clears or neither is. A clear removes the id's
    /// whole subtree, so a later non-clear never supersedes it.
    #[must_use]
    pub fn supersedes(&self, older: &Self) -> bool {
        (self.state == ReportState::Clear) == (older.state == ReportState::Clear)
            && self.id == older.id
    }
}

/// A signal for the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusInput {
    /// An OSC 9;4 progress report, or removal.
    Progress(Option<Progress>),
    /// A program's report.
    Report(StatusReport),
    /// A desktop notification request; the text is `TerminalNotification::status_text`.
    Notification(String),
    /// The bell rang.
    Bell,
    /// A command mark. Only the variant, the exit status and `CommandRun::trusted` are read.
    ///
    /// While an interactive prompt is in front, the marks can be those of a shell on its far side.
    /// So a start then counts only when it is trusted, and a [`CommandEvent::Prompt`] is ignored.
    Command(CommandEvent),
    /// Output arrived.
    Output,
    /// The user typed into the terminal.
    UserInput,
    /// Whether a shell (not another program) owns the foreground. The shell's return ends a
    /// running command's Working and its pending `long_running` timer; a command that counted as
    /// working still gives Done or Failed when it finishes, and a program after the return counts
    /// from its own start (so in `a && b`, a sample that sees the shell between the two drops
    /// Working until `b` has run `long_running`).
    ForegroundShell(bool),
    /// Whether the program in front is an interactive prompt. Sent when that changes, after the
    /// `ForegroundShell(false)` that reported the program; ignored while the shell is in front.
    /// A prompt is Working only while it prints, and its end gives no Done or Failed, except for
    /// its `failure_exit`. `None`, or the shell's return, ends it.
    Prompt(Option<Prompt>),
    /// Whether the terminal is on screen.
    Visible(bool),
    /// The user looked at the terminal.
    Seen,
}

#[derive(Clone, Debug)]
struct Record {
    progress: Option<u8>,
    id: Option<String>,
    state: ReportState,
    app: Option<String>,
    title: Option<String>,
    msg: Option<String>,
    updated: u64,
    /// A Done or Error record still present when the shell took the foreground back: its
    /// program is gone, so it gives its status and message only.
    result: bool,
}

impl Record {
    fn status(&self) -> Status {
        match self.state {
            ReportState::Blocked => Status::NeedsYou,
            ReportState::Error => Status::Failed,
            ReportState::Done => Status::Done,
            ReportState::Working => Status::Working,
            ReportState::Idle | ReportState::Clear => Status::Idle,
        }
    }

    fn depth(&self) -> usize {
        self.id.as_deref().map_or(0, |i| i.split('/').count())
    }
}

/// Whether `id` is `prefix` or below it.
fn in_subtree(id: &str, prefix: &str) -> bool {
    id == prefix
        || id
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Foreground {
    Shell,
    Program,
    Prompt(AtPrompt),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Visibility {
    Visible,
    Hidden,
}

/// A bell or notification waiting for the user; the text is the notification's, if any.
#[derive(Clone, Debug)]
struct Attention {
    text: Option<String>,
}

/// Burst of output: when it began and when it last flowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Burst {
    start: Duration,
    last: Duration,
}

impl Burst {
    /// `burst` with output at `now`: a new one after a pause longer than `busy_min`.
    fn extend(burst: Option<Self>, now: Duration, busy_min: Duration) -> Self {
        let start = burst
            .filter(|b| now <= b.last + busy_min)
            .map_or(now, |b| b.start);
        Self { start, last: now }
    }

    fn length(&self) -> Duration {
        self.last.saturating_sub(self.start)
    }
}

/// The status engine of one terminal.
#[derive(Clone, Debug)]
pub struct StatusEngine {
    t: StatusThresholds,
    records: Vec<Record>,
    legacy_progress: Option<Progress>,
    counter: u64,
    foreground: Foreground,
    visibility: Visibility,
    new_output: bool,
    command: Option<RunningCommand>,
    command_result: Option<Status>,
    /// The output of a shell or an ordinary program; a prompt keeps its own ([`AtPrompt`]).
    burst: Option<Burst>,
    /// An ordinary program has gone quiet.
    gone_quiet: bool,
    attention: Option<Attention>,
}

impl StatusEngine {
    /// Replaces the time limits; the next tick applies them to running timers.
    pub fn set_thresholds(&mut self, t: StatusThresholds) {
        self.t = t;
    }

    /// An engine with the given thresholds, for a visible terminal with a shell in the foreground.
    pub fn new(t: StatusThresholds) -> Self {
        Self {
            t,
            records: Vec::new(),
            legacy_progress: None,
            counter: 0,
            foreground: Foreground::Shell,
            visibility: Visibility::Visible,
            new_output: false,
            command: None,
            command_result: None,
            burst: None,
            gone_quiet: false,
            attention: None,
        }
    }

    /// Applies `input` at `now`. True when [`status`](Self::status),
    /// [`message`](Self::message) or [`title`](Self::title) changed.
    pub fn apply(&mut self, input: StatusInput, now: Duration) -> bool {
        let before = self.snapshot();
        self.expire(now);
        self.handle(input, now);
        self.expire(now);
        before != self.snapshot()
    }

    /// Lets time-based states fire. True when status, message or title changed.
    pub fn tick(&mut self, now: Duration) -> bool {
        let before = self.snapshot();
        self.expire(now);
        before != self.snapshot()
    }

    /// The current attention state.
    pub fn status(&self) -> Status {
        loudest(
            self.records
                .iter()
                .map(Record::status)
                .chain(
                    self.command
                        .as_ref()
                        .is_some_and(RunningCommand::working)
                        .then_some(Status::Working),
                )
                .chain(self.at_prompt().map(AtPrompt::status))
                .chain(self.command_result)
                .chain(self.gone_quiet.then_some(Status::GoneQuiet))
                .chain(self.attention.is_some().then_some(Status::NeedsYou))
                .chain(self.new_output.then_some(Status::NewOutput)),
        )
    }

    /// What the program in front says of itself: the loudest of its own status records, or `None` without one. A command
    /// that has run for long, output and a bell don't count. A result whose program has ended doesn't either.
    pub fn reported(&self) -> Option<Status> {
        let own = self.records.iter().filter(|r| !r.result);
        own.map(Record::status).max()
    }

    /// The loudest active report wins, newest first on ties. A standalone
    /// OSC 9;4 never overwrites a program status record or its attention.
    pub fn progress(&self) -> Option<Progress> {
        self.records
            .iter()
            .filter(|r| matches!(r.state, ReportState::Working | ReportState::Blocked))
            .max_by_key(|r| (r.status(), r.updated))
            .map(|r| Progress::Running(r.progress))
            .or(self.legacy_progress)
    }

    /// The message to show: from the loudest record that has one, else the notification text.
    pub fn message(&self) -> Option<&str> {
        self.records
            .iter()
            .filter(|r| r.status() != Status::Idle && r.msg.is_some())
            .max_by_key(|r| (r.status(), r.updated))
            .and_then(|r| r.msg.as_deref())
            .or(self.attention.as_ref().and_then(|a| a.text.as_deref()))
    }

    /// Whether a command the shell marked as started has not ended: no end mark and no prompt since.
    pub fn command_running(&self) -> bool {
        self.command.is_some()
    }

    /// The root record's app name, or the nearest record's.
    pub fn app(&self) -> Option<&str> {
        self.records
            .iter()
            .filter(|r| r.app.is_some())
            .min_by_key(|r| r.depth())
            .and_then(|r| r.app.as_deref())
    }

    /// The root record's title.
    pub fn title(&self) -> Option<&str> {
        self.records
            .iter()
            .find(|r| r.id.is_none())
            .and_then(|r| r.title.as_deref())
    }

    /// When [`tick`](Self::tick) next needs to run, if a timer is pending.
    pub fn next_deadline(&self) -> Option<Duration> {
        let command = self.command.as_ref().and_then(|c| c.next_deadline(&self.t));
        let output = match &self.foreground {
            Foreground::Program if !self.gone_quiet => self
                .burst
                .filter(|b| b.length() >= self.t.busy_min)
                .map(|b| b.last + self.t.quiet_after),
            Foreground::Shell | Foreground::Program => None,
            Foreground::Prompt(at) => at.next_deadline(&self.t),
        };
        command.into_iter().chain(output).min()
    }

    /// The interactive prompt in front, if one is.
    fn at_prompt(&self) -> Option<&AtPrompt> {
        match &self.foreground {
            Foreground::Prompt(at) => Some(at),
            Foreground::Shell | Foreground::Program => None,
        }
    }

    fn snapshot(&self) -> (Status, Option<String>, Option<String>, Option<Progress>) {
        (
            self.status(),
            self.message().map(str::to_owned),
            self.title().map(str::to_owned),
            self.progress(),
        )
    }

    fn expire(&mut self, now: Duration) {
        if let Some(c) = &mut self.command {
            c.expire(now, &self.t);
        }
        match &mut self.foreground {
            Foreground::Shell => {}
            Foreground::Program => {
                if let Some(b) = self.burst
                    && b.length() >= self.t.busy_min
                    && now >= b.last + self.t.quiet_after
                {
                    self.gone_quiet = true;
                    self.burst = None;
                }
            }
            Foreground::Prompt(at) => at.expire(now, &self.t),
        }
    }

    fn handle(&mut self, input: StatusInput, now: Duration) {
        match input {
            StatusInput::Progress(progress) => self.set_legacy_progress(progress),
            StatusInput::Report(r) => self.report(r),
            StatusInput::Notification(text) => {
                if self.may_attract() {
                    self.attention = Some(Attention { text: Some(text) });
                }
            }
            StatusInput::Bell => {
                if self.may_attract() {
                    self.attention = Some(Attention { text: None });
                }
            }
            StatusInput::Command(event) => self.command_mark(&event, now),
            StatusInput::Output => {
                if let Foreground::Prompt(at) = &mut self.foreground {
                    at.output(now, &self.t);
                } else {
                    self.gone_quiet = false;
                    self.burst = Some(Burst::extend(self.burst, now, self.t.busy_min));
                }
                if self.visibility == Visibility::Hidden {
                    self.new_output = true;
                }
            }
            StatusInput::UserInput => {
                self.attention = None;
                self.gone_quiet = false;
                self.burst = None;
                if let Foreground::Prompt(at) = &mut self.foreground {
                    at.rest();
                }
            }
            StatusInput::ForegroundShell(true) => {
                if let Some(c) = &mut self.command {
                    c.shell_returned();
                }
                self.shell_in_foreground();
            }
            StatusInput::ForegroundShell(false) => self.program_in_foreground(now),
            StatusInput::Prompt(Some(prompt)) => self.prompt_in_foreground(prompt),
            StatusInput::Prompt(None) => self.prompt_gone(now),
            StatusInput::Visible(v) => {
                self.visibility = if v {
                    Visibility::Visible
                } else {
                    Visibility::Hidden
                }
            }
            StatusInput::Seen => {
                self.new_output = false;
                self.command_result = None;
                let shell = self.foreground == Foreground::Shell;
                self.records.retain_mut(|r| {
                    if !matches!(r.state, ReportState::Done | ReportState::Error) {
                        return true;
                    }
                    if shell || r.result {
                        return false;
                    }
                    r.state = ReportState::Idle;
                    r.msg = None;
                    true
                });
            }
        }
    }

    fn command_mark(&mut self, event: &CommandEvent, now: Duration) {
        let at_prompt = self.at_prompt().map(|at| at.prompt);
        match event {
            CommandEvent::Prompt => {
                if at_prompt.is_none() {
                    self.command = None;
                    self.shell_in_foreground();
                }
            }
            CommandEvent::Started(run) => {
                if at_prompt.is_some() && !run.trusted {
                    return;
                }
                let mut command = RunningCommand::new(now);
                if let Some(prompt) = at_prompt {
                    command.prompt_in_front(prompt);
                }
                self.command = Some(command);
                self.command_result = None;
            }
            CommandEvent::Finished(f) => {
                self.legacy_progress = None;
                // At a prompt, a command unknown here ran on its far side: its end changes nothing.
                let Some(c) = self.command.take() else {
                    return;
                };
                if let Some(result) = c.result(f.exit, now, &self.t) {
                    self.command_result = Some(result);
                }
                if let Foreground::Prompt(at) = &mut self.foreground {
                    at.rest();
                }
            }
        }
    }

    fn program_in_foreground(&mut self, now: Duration) {
        if self.at_prompt().is_some() {
            return;
        }
        if let Some(c) = &mut self.command {
            c.program_in_front(now);
        }
        if self.foreground == Foreground::Shell {
            self.foreground = Foreground::Program;
            self.burst = None;
            self.gone_quiet = false;
        }
    }

    fn prompt_in_foreground(&mut self, prompt: Prompt) {
        match &mut self.foreground {
            Foreground::Shell => return,
            Foreground::Program => {
                self.foreground = Foreground::Prompt(AtPrompt::new(prompt));
                // It can be an earlier program's output: a poll can miss the shell between two.
                self.burst = None;
                self.gone_quiet = false;
            }
            Foreground::Prompt(at) => at.prompt = prompt,
        }
        if let Some(c) = &mut self.command {
            c.prompt_in_front(prompt);
        }
    }

    /// The program in front is no prompt. After one, it is another program with its own start.
    fn prompt_gone(&mut self, now: Duration) {
        if self.at_prompt().is_none() {
            return;
        }
        self.foreground = Foreground::Program;
        if let Some(c) = &mut self.command {
            c.prompt_gone(now);
        }
    }

    /// A bell or notification counts only for a non-shell program with no status record; an
    /// unseen result belongs to a program that has ended.
    fn may_attract(&self) -> bool {
        self.foreground != Foreground::Shell && self.records.iter().all(|r| r.result)
    }

    fn shell_in_foreground(&mut self) {
        self.legacy_progress = None;
        self.foreground = Foreground::Shell;
        self.records
            .retain(|r| matches!(r.state, ReportState::Done | ReportState::Error));
        for r in &mut self.records {
            r.result = true;
            r.app = None;
            r.title = None;
        }
        self.burst = None;
        self.gone_quiet = false;
        self.attention = None;
    }

    fn set_legacy_progress(&mut self, progress: Option<Progress>) {
        if self.records.iter().all(|r| r.result) {
            self.legacy_progress = progress;
        }
    }

    fn report(&mut self, r: StatusReport) {
        self.legacy_progress = None;
        self.counter += 1;
        if r.state == ReportState::Clear {
            match r.id.as_deref() {
                None => self.records.clear(),
                Some(prefix) => self
                    .records
                    .retain(|rec| !rec.id.as_deref().is_some_and(|i| in_subtree(i, prefix))),
            }
            return;
        }
        let record = Record {
            progress: r.progress,
            id: r.id,
            state: r.state,
            app: r.app,
            title: r.title,
            msg: r.msg,
            updated: self.counter,
            result: false,
        };
        if let Some(slot) = self.records.iter_mut().find(|x| x.id == record.id) {
            *slot = record;
            return;
        }
        if self.records.len() >= MAX_RECORDS
            && let Some(oldest) = self
                .records
                .iter()
                .enumerate()
                .min_by_key(|(_, x)| x.updated)
                .map(|(i, _)| i)
        {
            self.records.swap_remove(oldest);
        }
        self.records.push(record);
    }
}

#[cfg(test)]
mod tests;
