//! One terminal as the host sees it, and the loop that runs its monitor.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use witty_core::TerminalId;
use witty_core::messaging::AgentProcess;
use witty_core::{
    ActivityEvent, AdapterId, AgentEvent, AgentInput, AgentMonitor, AgentOutput, AgentSessionId,
    AgentSink, Detection, ForegroundProcess,
};
use witty_core::{truncate_bytes, truncate_chars};

use super::background::Background;
use super::budget::{Budget, Spent};
use super::wake::Named;
use crate::files::{self, Watch};
use crate::guard::guarded;
use crate::{MAX_COMMAND_TEXT_CHARS, MAX_OUTPUT_BYTES, MAX_TITLE_CHARS};

/// Most monitor steps one drive may take (each answered read is a step), counted across its slices
/// and including the inputs that joined its queue meanwhile; past it the rest of the queue is
/// dropped, so a monitor that keeps asking cannot keep the host thread busy.
pub(super) const MAX_STEPS: usize = 4096;

/// Cuts the agent-supplied text of `event` to the host's caps, on a character boundary, and frees
/// what was cut (`String::truncate` alone keeps the allocation).
fn cut_event(event: &mut ActivityEvent) {
    match event {
        ActivityEvent::CommandStarted { command, .. } => {
            if truncate_chars(command, MAX_COMMAND_TEXT_CHARS) {
                command.shrink_to_fit();
            }
        }
        ActivityEvent::CommandFinished { output, .. } => {
            if truncate_bytes(output, MAX_OUTPUT_BYTES) {
                output.shrink_to_fit();
            }
        }
    }
}

/// The adapter running a terminal's monitor.
pub(super) struct Agent {
    pub(super) adapter: usize,
    /// The detection the monitor started with: its read rights.
    pub(super) detection: Detection,
    /// The most recent detection.
    pub(super) latest: Detection,
    pub(super) monitor: Box<dyn AgentMonitor>,
    /// The adapter's file roots: a read or watch outside them is refused.
    pub(super) roots: Arc<[PathBuf]>,
    pub(super) watches: Vec<Watch>,
    /// The session the monitor names now.
    pub(super) session: Option<AgentSessionId>,
    /// It named one since the other terminals were last told.
    pub(super) named_now: bool,
}

/// Only a legacy hook is evidence for an unnamed adapter.
#[derive(Default)]
pub(super) enum HookSource {
    #[default]
    None,
    Legacy,
    Named(AdapterId),
}

/// What the host knows about one terminal.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a fact by itself, not one state"
)]
pub(super) struct Terminal {
    pub(super) cwd: Option<String>,
    pub(super) profile_adapter: Option<AdapterId>,
    /// Whether the server has said what is in the foreground. Until then an agent named by the profile has no known
    /// process.
    pub(super) foreground_told: bool,
    /// The foreground process group's leader the server last reported.
    pub(super) foreground_pid: Option<u32>,
    /// Whether that is the terminal's shell.
    pub(super) foreground_shell: bool,
    /// The leader's identity when last looked up.
    pub(super) leader: Option<ForegroundProcess>,
    /// The process of the foreground group an adapter recognised, else the leader.
    pub(super) foreground: Option<ForegroundProcess>,
    /// The identity files the adapters named for `foreground`, as read.
    pub(super) identity_files: Vec<(String, Vec<u8>)>,
    /// Whether an adapter recognised `foreground` by process.
    pub(super) matched: bool,
    /// Polls since the foreground changed while an unrecognised program is sampled again;
    /// `None` once that window is over.
    pub(super) recheck_poll: Option<u8>,
    /// Hook evidence since the shell last had the foreground.
    pub(super) hook: HookSource,
    pub(super) status_app: Option<String>,
    /// What runs behind the shell, while that is in front.
    pub(super) background: Background,
    pub(super) agent: Option<Agent>,
    /// The agent's process as last reported, with its adapter. It outlives `agent` while the agent is stopped.
    pub(super) process: Option<(usize, AgentProcess)>,
    /// Whether the sink was told that the agent has to start again before it can use messages.
    pub(super) needs_restart: bool,
    /// The last session its monitor named, for a wake.
    pub(super) named: Option<Named>,
    /// Activity survives an agent's exit until the next monitor starts.
    pub(super) had_monitor: bool,
    /// What a drive left when it used its slice: its monitor's next inputs wait here, in order,
    /// behind the other terminals' work.
    pub(super) deferred: Option<Deferred>,
}

impl Terminal {
    /// The adapter of the agent that runs here, on this machine.
    pub(super) fn local_agent(&self) -> Option<usize> {
        let agent = self.agent.as_ref()?;
        agent.latest.is_local().then_some(agent.adapter)
    }

    /// Ends the terminal's monitor and drops the inputs it had waiting.
    pub(super) fn end_monitor(&mut self) {
        self.agent = None;
        self.deferred = None;
    }
}

/// A drive's remaining inputs, and the steps it had taken (they count toward [`MAX_STEPS`]).
pub(super) struct Deferred {
    queue: VecDeque<AgentInput>,
    steps: usize,
}

/// The budget a drive keeps to and the clock it reads, before and after each step.
#[derive(Clone, Copy)]
pub(super) struct Pace<'a> {
    pub(super) budget: Budget,
    pub(super) clock: &'a dyn Fn() -> Instant,
}

/// Whether a drive left work behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub(super) enum Driven {
    /// Nothing is left: the inputs ran out, or the monitor ended.
    Done,
    /// The drive used its slice: its remaining inputs wait in [`Terminal::deferred`].
    Deferred,
}

/// Where one [`drive`] sends its events: activity is collected and sent as one
/// [`AgentEvent::Activity`], flushed before any other event so the order holds, and at the
/// end.
struct Out<'a> {
    sink: &'a dyn AgentSink,
    terminal: TerminalId,
    activity: Vec<ActivityEvent>,
}

impl Out<'_> {
    fn event(&mut self, ev: AgentEvent) {
        self.flush();
        self.sink.event(ev);
    }

    fn flush(&mut self) {
        if !self.activity.is_empty() {
            self.sink.event(AgentEvent::Activity {
                terminal: self.terminal,
                events: std::mem::take(&mut self.activity),
            });
        }
    }
}

/// Starts `t`'s new monitor: acts on its first `outputs`, then drives what they bring, as
/// [`drive`] does. Inputs an earlier monitor left waiting are dropped.
pub(super) fn start(
    sink: &dyn AgentSink,
    terminal: TerminalId,
    t: &mut Terminal,
    pace: Pace<'_>,
    outputs: Vec<AgentOutput>,
) -> Driven {
    t.deferred = None;
    let mut out = Out {
        sink,
        terminal,
        activity: Vec::new(),
    };
    let driven = run(&mut out, t, pace, VecDeque::new(), outputs, 0);
    out.flush();
    driven
}

/// Hands each of `queue` to `t`'s monitor and acts on what it returns, until nothing is left:
/// answered reads and first watch polls go back on the queue. The activity found meanwhile
/// reaches the sink as one event (or one per run between other events). If the drive uses its
/// slice the rest waits in [`Terminal::deferred`]; inputs for a terminal already waiting join
/// the end of its queue, so they keep their order.
pub(super) fn drive(
    sink: &dyn AgentSink,
    terminal: TerminalId,
    t: &mut Terminal,
    pace: Pace<'_>,
    queue: VecDeque<AgentInput>,
) -> Driven {
    if let Some(d) = t.deferred.as_mut() {
        d.queue.extend(queue);
        return Driven::Deferred;
    }
    let mut out = Out {
        sink,
        terminal,
        activity: Vec::new(),
    };
    let driven = run(&mut out, t, pace, queue, Vec::new(), 0);
    out.flush();
    driven
}

/// Drives the inputs `t` has waiting, for one slice, as [`drive`] does.
pub(super) fn resume(
    sink: &dyn AgentSink,
    terminal: TerminalId,
    t: &mut Terminal,
    pace: Pace<'_>,
) -> Driven {
    let Some(d) = t.deferred.take() else {
        return Driven::Done;
    };
    let mut out = Out {
        sink,
        terminal,
        activity: Vec::new(),
    };
    let driven = run(&mut out, t, pace, d.queue, Vec::new(), d.steps);
    out.flush();
    driven
}

/// Acts on a new monitor's first `outputs` (a step of its own), then runs the queue, a step per
/// input, `steps` already taken. After each step the budget is read: a step over the slow-step
/// threshold is reported and the monitor runs on; with the slice used and inputs left, they wait
/// in [`Terminal::deferred`].
fn run(
    out: &mut Out<'_>,
    t: &mut Terminal,
    pace: Pace<'_>,
    mut queue: VecDeque<AgentInput>,
    first: Vec<AgentOutput>,
    mut steps: usize,
) -> Driven {
    let terminal = out.terminal;
    let drive_start = (pace.clock)();
    let mut step_start = drive_start;
    let mut first = Some(first).filter(|o| !o.is_empty());
    loop {
        let Some(agent) = t.agent.as_mut() else {
            return Driven::Done;
        };
        let outputs = if let Some(first) = first.take() {
            first
        } else {
            let Some(input) = queue.pop_front() else {
                return Driven::Done;
            };
            steps += 1;
            if steps > MAX_STEPS {
                tracing::warn!(
                    terminal = terminal.get(),
                    cap = MAX_STEPS,
                    dropped = queue.len() + 1,
                    "agent monitor input queue reached the step cap; the rest of it is dropped"
                );
                return Driven::Done;
            }
            let Some(outputs) = guarded("monitor input", || agent.monitor.handle(input)) else {
                t.end_monitor();
                out.event(AgentEvent::Ended { terminal });
                return Driven::Done;
            };
            outputs
        };
        for o in outputs {
            if matches!(o, AgentOutput::SessionCleared) {
                agent.session = None;
            }
            if let AgentOutput::Session(session) = &o {
                agent.session = Some(session.clone());
                agent.named_now = true;
                t.named = Some(Named {
                    session: session.clone(),
                    adapter: agent.adapter,
                    process: t.process.map(|(_, p)| p),
                });
            }
            act(out, agent, o, &mut queue);
        }
        let now = (pace.clock)();
        if let Some(took) = pace.budget.slow(step_start, now) {
            tracing::warn!(
                terminal = terminal.get(),
                took_ms = took.as_millis(),
                threshold_ms = pace.budget.slow_step.as_millis(),
                "agent monitor step was slow; the host thread waited for it, and the monitor runs on"
            );
        }
        match pace.budget.after_step(drive_start, now) {
            Spent::Within => step_start = now,
            Spent::SliceUsed if queue.is_empty() => return Driven::Done,
            Spent::SliceUsed => {
                t.deferred = Some(Deferred { queue, steps });
                return Driven::Deferred;
            }
        }
    }
}

/// Performs one monitor output: facts go out, reads, watches and finds are done here.
fn act(out: &mut Out<'_>, agent: &mut Agent, o: AgentOutput, queue: &mut VecDeque<AgentInput>) {
    let terminal = out.terminal;
    match o {
        AgentOutput::Title(mut title) => {
            if truncate_chars(&mut title, MAX_TITLE_CHARS) {
                title.shrink_to_fit();
            }
            out.event(AgentEvent::Title { terminal, title });
        }
        AgentOutput::Session(session) => out.event(AgentEvent::Session { terminal, session }),
        AgentOutput::SessionCleared => out.event(AgentEvent::SessionCleared { terminal }),
        AgentOutput::Conversation { session, exists } => out.event(AgentEvent::Conversation {
            terminal,
            session,
            exists,
        }),
        AgentOutput::Idle(idle) => out.event(AgentEvent::Idle { terminal, idle }),
        AgentOutput::Activity(mut event) => {
            cut_event(&mut event);
            out.activity.push(event);
        }
        AgentOutput::ActivityReset => out.event(AgentEvent::ActivityReset { terminal }),
        AgentOutput::Read { path, max_bytes } => {
            if let Some(open) = files::confine(&agent.roots, &path) {
                queue.push_back(files::read_at(&open, &path, max_bytes));
            } else {
                tracing::debug!(path = %path.escape_debug(), "agent read outside its file roots");
                queue.push_back(AgentInput::FileMissing { path });
            }
        }
        AgentOutput::Watch { path } => {
            let Some(open) = files::confine(&agent.roots, &path) else {
                tracing::debug!(path = %path.escape_debug(), "agent watch outside its file roots");
                return;
            };
            agent.watches.retain(|w| w.path() != path);
            let mut w = Watch::at(path, open);
            queue.extend(w.poll());
            agent.watches.push(w);
        }
        AgentOutput::Unwatch { path } => agent.watches.retain(|w| w.path() != path),
        AgentOutput::Find { root, file_name } => {
            if let Some(open) = files::confine(&agent.roots, &root) {
                queue.push_back(files::find_at(&open, &root, &file_name));
            } else {
                tracing::debug!(root = %root.escape_debug(), "agent find outside its file roots");
                queue.push_back(AgentInput::Found {
                    root,
                    file_name,
                    paths: Vec::new(),
                    complete: false,
                });
            }
        }
        AgentOutput::FindNested {
            root,
            depth,
            suffix,
        } => {
            if let Some(open) = files::confine(&agent.roots, &root) {
                queue.push_back(files::find_nested_at(&open, &root, depth, &suffix));
            } else {
                tracing::debug!(root = %root.escape_debug(), "agent nested find outside its file roots");
                queue.push_back(AgentInput::FoundNested {
                    root,
                    depth,
                    suffix,
                    paths: Vec::new(),
                });
            }
        }
    }
}
