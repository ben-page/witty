//! Messages between agents, as the host sees them: which agents take part, and the commands that tell an agent that
//! messages wait for it (ADR-0022).
//!
//! A command runs on a short-lived thread of its own (`witty-agents-wake`), at most [`MAX_RUNNING`] at once and one for
//! each terminal, and is tried once more if it fails. Its success says that the agent's program took the notice, not that
//! the agent woke. The wakes for a session that come while its terminal's command runs become one, which follows it: they
//! may be for messages that came too late for that command. What a wake is for can change while it waits, so that is
//! looked at just before each try.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_core::messaging::AgentProcess;
use witty_core::{
    AdapterId, AgentEvent, AgentSessionId, ConsentState, ConsentStore, MESSAGE_NOTICE, StoreError,
    TerminalId, WakeId,
};

use super::command::{CommandRunner, SystemRunner};
use super::{HostThread, Registered};
use crate::control::Ancestors;
use crate::guard::guarded;

/// How long one command may take by default.
pub(super) const WAKE_LIMIT: Duration = Duration::from_secs(10);
/// Most commands that run at once, each for another terminal.
const MAX_RUNNING: usize = 4;
/// The name of a thread that runs a command.
const THREAD_NAME: &str = "witty-agents-wake";
/// What a command has from the agent's own process beside the variables its adapter names: they tell where the agent's
/// programs and files are.
const FROM_THE_AGENT: [&str; 2] = ["PATH", "HOME"];
/// The variables that make a process one of a terminal's: a command that has them could act as that terminal's agent.
const OWN_PREFIX: &str = "WITTY_";

/// What the host needs for messages between agents.
pub struct HostMessaging {
    /// The user's answers: messages are on for an adapter with a stored [`ConsentState::Added`] and off for every other
    /// one. The host only loads them.
    pub consent: Box<dyn ConsentStore>,
    /// Runs the commands that wake agents.
    pub runner: Arc<dyn CommandRunner>,
    /// The server's environment. A command gets it without Witty's own variables, and with the agent process's values
    /// where that has its own.
    pub env: Vec<(String, String)>,
    /// Tells the control socket which agent a caller belongs to.
    pub ancestors: Ancestors,
}

impl HostMessaging {
    /// Messages are off for every agent, and no caller belongs to one.
    #[must_use]
    pub fn off() -> Self {
        Self {
            consent: Box::new(NoAnswers),
            runner: Arc::new(SystemRunner),
            env: Vec::new(),
            ancestors: Arc::new(|_| Vec::new()),
        }
    }
}

/// The user was never asked.
struct NoAnswers;

impl ConsentStore for NoAnswers {
    fn load(&self) -> Result<Vec<(AdapterId, ConsentState)>, StoreError> {
        Ok(Vec::new())
    }

    fn save(&self, _: &[(AdapterId, ConsentState)]) -> Result<(), StoreError> {
        Ok(())
    }
}

/// The last session a terminal's monitor named. It stays while its agent is stopped, or shows no session for a moment.
pub(super) struct Named {
    pub(super) session: AgentSessionId,
    pub(super) adapter: usize,
    /// The agent's process then, if it was known.
    pub(super) process: Option<AgentProcess>,
}

/// A wake to run.
struct Job {
    terminal: TerminalId,
    session: AgentSessionId,
    /// The latest of the wakes it is for.
    wake: WakeId,
    /// It failed once.
    again: bool,
}

/// A command that ended.
pub(super) struct Done {
    job: Job,
    result: Result<(), String>,
}

/// The commands that run or wait for their turn.
pub(super) struct Wakes {
    runner: Arc<dyn CommandRunner>,
    env: Vec<(String, String)>,
    limit: Duration,
    /// The terminals a command runs for.
    running: HashSet<TerminalId>,
    waiting: VecDeque<Job>,
    done: (Sender<Done>, Receiver<Done>),
}

impl Wakes {
    pub(super) fn new(
        runner: Arc<dyn CommandRunner>,
        env: Vec<(String, String)>,
        limit: Duration,
    ) -> Self {
        Self {
            runner,
            env,
            limit,
            running: HashSet::new(),
            waiting: VecDeque::new(),
            done: unbounded(),
        }
    }

    /// Where the commands that ended arrive, for [`HostThread::on_woken`].
    pub(super) fn done(&self) -> Receiver<Done> {
        self.done.1.clone()
    }

    fn start(&mut self, job: Job, mut argv: Vec<String>, env: Vec<(String, String)>) {
        let (runner, limit, done) = (Arc::clone(&self.runner), self.limit, self.done.0.clone());
        let failed = Job {
            session: job.session.clone(),
            ..job
        };
        let spawned = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                use_what_is_there(&mut argv);
                let result = guarded("wake command", || runner.run(&argv, &env, limit))
                    .unwrap_or_else(|| Err("an internal error".to_owned()))
                    .map(drop);
                let _ = done.send(Done { job, result });
            });
        self.running.insert(failed.terminal);
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "no thread to wake an agent");
            let _ = self.done.0.send(Done {
                job: failed,
                result: Err("Witty could not start a thread for it".to_owned()),
            });
        }
    }
}

/// An update can remove the file that the agent was started from: then the program's name alone, to look it up.
fn use_what_is_there(argv: &mut [String]) {
    let Some(program) = argv.first_mut() else {
        return;
    };
    let path = Path::new(program.as_str());
    if path.is_absolute()
        && !path.exists()
        && let Some(name) = path.file_name().and_then(|n| n.to_str())
    {
        *program = name.to_owned();
    }
}

/// Whether a session can be woken in its terminal.
enum Aim {
    /// The agent that runs it is there.
    There {
        adapter: usize,
        process: Option<AgentProcess>,
    },
    /// The agent is there, and has another session.
    OtherSession,
    /// The agent or its terminal is gone, which the server is told anyway.
    Gone,
}

/// The adapters for which the user let agents exchange messages.
pub(super) fn allowed(store: &dyn ConsentStore) -> Vec<AdapterId> {
    let answers = store.load().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "the answers about agent messages are not loaded; they stay off");
        Vec::new()
    });
    answers
        .into_iter()
        .filter(|(_, state)| *state == ConsentState::Added)
        .map(|(id, _)| id)
        .collect()
}

/// Keeps in `store` that the user turned messages off for `id`, unless they are off there.
fn remember_off(store: &dyn ConsentStore, id: &AdapterId) -> Result<(), StoreError> {
    let mut answers = store.load()?;
    let on = |(a, state): &&mut (AdapterId, ConsentState)| a == id && *state == ConsentState::Added;
    let Some((_, state)) = answers.iter_mut().find(on) else {
        return Ok(());
    };
    *state = ConsentState::Never;
    store.save(&answers)
}

impl HostThread {
    /// Tells the server which agents can exchange messages, and which may.
    pub(super) fn announce_messaging(&self) {
        for a in &self.adapters {
            self.announce_messaging_of(a);
        }
    }

    fn announce_messaging_of(&self, a: &Registered) {
        if let Some((caller, waits)) = a.messaging {
            self.sink.event(AgentEvent::Messaging {
                adapter: a.id.clone(),
                name: a.name.clone(),
                on: self.messaging_on.contains(&a.id),
                caller,
                waits,
            });
        }
    }

    /// The user turned messages on or off for the agents of `id`. Nothing here can turn them on: that changes the
    /// agent's settings, which the user has to see and allow first.
    ///
    /// Off is saved whenever the store says otherwise, also if they were off here: the last save may have failed. The
    /// wakes that wait are dropped without a word, as the server forgets them when it hears that messages are off.
    pub(super) fn set_messaging(&mut self, id: &AdapterId, on: bool) {
        let Some(index) = self.adapters.iter().position(|a| a.id == *id) else {
            tracing::warn!(adapter = %id, "messages for an unknown adapter ignored");
            return;
        };
        let a = &self.adapters[index];
        if !on {
            self.messaging_on.retain(|other| other != id);
            let terminals = &self.terminals;
            self.wakes.waiting.retain(|j| {
                let named = terminals.get(&j.terminal).and_then(|t| t.named.as_ref());
                named.is_none_or(|n| n.adapter != index)
            });
            if let Err(e) = remember_off(&*self.messaging_consent, id) {
                tracing::warn!(adapter = %id, error = %e, "messages turned off, but not saved");
                self.sink.event(AgentEvent::Notice(format!(
                    "Could not save that messages are off for {}; they may be on again after the server restarts: {e}",
                    a.name
                )));
            }
        }
        self.announce_messaging_of(a);
    }

    /// Messages wait for `session` in `terminal`, says `wake`.
    pub(super) fn wake(&mut self, terminal: TerminalId, session: AgentSessionId, wake: WakeId) {
        let mut waiting = self.wakes.waiting.iter_mut();
        if let Some(same) = waiting.find(|j| j.terminal == terminal && j.session == session) {
            same.wake = wake;
            return;
        }
        self.wakes.waiting.push_back(Job {
            terminal,
            session,
            wake,
            again: false,
        });
        self.start_wakes();
    }

    /// A command ended.
    pub(super) fn on_woken(&mut self, done: Done) {
        let Done { job, result } = done;
        self.wakes.running.remove(&job.terminal);
        let terminal = job.terminal.get();
        match result {
            Ok(()) => {
                tracing::debug!(terminal, "an agent's program took the notice of a message");
                self.sink.event(AgentEvent::NoticeTaken {
                    terminal: job.terminal,
                    session: job.session,
                    wake: job.wake,
                });
            }
            Err(why) if job.again => {
                tracing::info!(terminal, %why, "an agent could not be woken");
                self.wake_failed(job, why);
            }
            Err(why) => {
                tracing::debug!(terminal, %why, "an agent could not be woken; trying again");
                // At once, in the room it had: before the wakes that came for its terminal in the meantime.
                self.try_wake(Job { again: true, ..job });
            }
        }
        self.start_wakes();
    }

    /// Starts what waits, as far as there is room.
    fn start_wakes(&mut self) {
        while self.wakes.running.len() < MAX_RUNNING {
            let Wakes {
                waiting, running, ..
            } = &mut self.wakes;
            let next = waiting.iter().position(|j| !running.contains(&j.terminal));
            let Some(job) = next.and_then(|i| waiting.remove(i)) else {
                return;
            };
            self.try_wake(job);
        }
    }

    /// Starts the command of `job` if its session is still there and messages are on for its agent.
    fn try_wake(&mut self, job: Job) {
        match self.aim(&job) {
            Aim::Gone => {}
            Aim::OtherSession => {
                self.wake_failed(job, "its session changed in the meantime".to_owned());
            }
            Aim::There { adapter, process } => {
                let a = &self.adapters[adapter];
                // Turned off since it was asked for: the server forgets it too.
                if a.messaging.is_none() || self.messaging_on.contains(&a.id) {
                    self.start_wake(job, adapter, process);
                }
            }
        }
    }

    fn start_wake(&mut self, job: Job, adapter: usize, process: Option<AgentProcess>) {
        // Looked up again: its executable can have been replaced since it was recognised.
        let sampled = process.map(|p| {
            self.sample(p.pid)
                .filter(|now| now.start_ticks == p.start_ticks)
        });
        if let Some(None) = sampled {
            // It is gone, and the server will hear of it.
            return;
        }
        let process = sampled.flatten();
        let a = &self.adapters[adapter];
        let argv = guarded("wake", || {
            a.adapter
                .messaging()?
                .wake(&job.session, process.as_ref(), MESSAGE_NOTICE)
        })
        .flatten();
        let Some(argv) = argv else {
            self.wake_failed(job, "this agent cannot be woken".to_owned());
            return;
        };
        let env = self.command_env(a, process.as_ref());
        self.wakes.start(job, argv, env);
    }

    /// The server's environment without what is Witty's own, and with the values of the agent's process, if that is
    /// known: its `PATH` and `HOME`, and the variables its adapter names. One of those that it does not have is left
    /// out, for the server's says nothing about that agent.
    fn command_env(
        &self,
        a: &Registered,
        process: Option<&witty_core::ForegroundProcess>,
    ) -> Vec<(String, String)> {
        let mut env = self.wakes.env.clone();
        env.retain(|(k, _)| !k.starts_with(OWN_PREFIX));
        let Some(p) = process else {
            return env;
        };
        let named = guarded("process_env", || a.adapter.process_env()).unwrap_or_default();
        for name in named {
            env.retain(|(k, _)| k != name);
            if let Some(value) = p.env_var(name) {
                env.push(((*name).to_owned(), value.to_owned()));
            }
        }
        for name in FROM_THE_AGENT {
            if let Some(value) = self.processes.env_var(p.pid, name) {
                env.retain(|(k, _)| k != name);
                env.push((name.to_owned(), value));
            }
        }
        env
    }

    fn aim(&self, job: &Job) -> Aim {
        let Some(t) = self.terminals.get(&job.terminal) else {
            return Aim::Gone;
        };
        let running = t.process.map(|(_, p)| p);
        let Some(named) = &t.named else {
            return Aim::OtherSession;
        };
        let there = match named.process {
            Some(_) => running == named.process,
            None => t.agent.as_ref().is_some_and(|a| a.adapter == named.adapter),
        };
        if !there {
            Aim::Gone
        } else if named.session == job.session {
            Aim::There {
                adapter: named.adapter,
                process: running,
            }
        } else {
            Aim::OtherSession
        }
    }

    /// Tells the server, unless the agent that was to be woken is gone.
    fn wake_failed(&self, job: Job, why: String) {
        if matches!(self.aim(&job), Aim::Gone) {
            return;
        }
        self.sink.event(AgentEvent::WakeFailed {
            terminal: job.terminal,
            session: job.session,
            wake: job.wake,
            why,
        });
    }
}
