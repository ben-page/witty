//! Carrying out what the user said about messages between agents (ADR-0022): the threads that change an agent's
//! configuration, one at a time for each kind, and what follows when one ends.

use std::io;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Instant;

use witty_core::{AdapterId, AfterSetup, ConsentState, MCP_SERVER_NAME, MessagingAnswer, WindowId};
use witty_platform::FileStamp;

use super::messaging_consent::Messages;
use super::messaging_setup::{Ended, Failure, Setup, Work};
use super::wake::THREAD_NAME;
use super::{HostThread, Registered};
use crate::guard::guarded;

/// What runs for a kind.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Running {
    On,
    Off,
    /// Messages are on, and what follows is not done yet.
    After,
}

pub(super) struct Job {
    pub(super) running: Running,
    pub(super) setup: Setup,
    /// The user turned them off meanwhile.
    pub(super) off: bool,
    /// They want them on again, and are asked in this window once all is off.
    pub(super) then_ask: Option<WindowId>,
    /// Why they could not be turned on, while what was done for it is undone.
    failure: Option<String>,
    /// The answer before they were to be turned on.
    before: Option<MessagingAnswer>,
    removal: Removal,
}

impl Job {
    fn new(running: Running, setup: Setup) -> Self {
        Self {
            running,
            setup,
            off: false,
            then_ask: None,
            failure: None,
            before: None,
            removal: Removal::Asked,
        }
    }
}

/// What a removal follows from, which decides what the user is told of its end.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Removal {
    /// The user turned messages off, or a failure did: they are told what is left.
    Asked,
    /// The store said at the start that a change was not finished: they are told either way.
    Found,
    /// Once more, with an agent that was opened since: they know what is left.
    Again,
}

/// Whether agents' configurations may be changed. An upgrade begins only while none is, and none is from then on.
#[derive(Default)]
pub(super) struct Gate(Mutex<GateState>);

#[derive(Default)]
struct GateState {
    held: bool,
    busy: bool,
}

impl Gate {
    fn state(&self) -> MutexGuard<'_, GateState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets no change begin, unless one runs.
    pub(super) fn hold(&self) -> bool {
        let mut state = self.state();
        state.held |= !state.busy;
        state.held
    }

    /// Lets changes begin again. Whether they could not.
    pub(super) fn release(&self) -> bool {
        std::mem::take(&mut self.state().held)
    }

    /// A change begins, if it may.
    fn enter(&self) -> bool {
        let mut state = self.state();
        state.busy |= !state.held;
        !state.held
    }

    /// No change runs any more.
    fn leave(&self) {
        self.state().busy = false;
    }
}

/// Starts a thread that does this. A test runs it when it wants to.
pub(super) type Threads = Box<dyn FnMut(Box<dyn FnOnce() + Send>) -> io::Result<()> + Send>;

pub(super) fn threads() -> Threads {
    Box::new(|work| {
        let thread = thread::Builder::new().name(THREAD_NAME.to_owned());
        thread.spawn(work).map(drop)
    })
}

/// A thread's work that ended.
pub(super) struct SetupDone {
    id: AdapterId,
    ended: Ended,
}

impl Messages {
    /// Starts `work` for `job` on a thread of its own.
    fn start(&mut self, work: Work, job: Job) {
        let (running, setup) = (job.running, &job.setup);
        let id = setup.agent.id.clone();
        let (thread_id, done, on_thread) = (id.clone(), self.done.0.clone(), setup.clone());
        let panicked = match running {
            Running::On => Ended::On(Err(Failure {
                why: "an internal error".to_owned(),
                left: Some(setup.all_left("Witty did not finish")),
            })),
            Running::Off => Ended::Off(Err(setup.all_left("an internal error"))),
            Running::After => Ended::After(Err("an internal error".to_owned())),
        };
        let spawned = (self.threads)(Box::new(move || {
            let ended = guarded("messages setup", || on_thread.carry_out(work)).unwrap_or(panicked);
            let _ = done.send(SetupDone {
                id: thread_id,
                ended,
            });
        }));
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "no thread to set up an agent for messages");
            let why = "Witty could not start a thread for it";
            let ended = match running {
                Running::On => Ended::On(Err(Failure::clean(why))),
                Running::Off => Ended::Off(Err(setup.all_left(why))),
                Running::After => Ended::After(Err(why.to_owned())),
            };
            let _ = self.done.0.send(SetupDone {
                id: id.clone(),
                ended,
            });
        }
        self.jobs.insert(id, job);
    }

    /// Another change may begin, or an upgrade, once none runs.
    fn rest(&self) {
        if self.jobs.is_empty() {
            self.gate.leave();
        }
    }
}

impl HostThread {
    /// The user said yes to `setup`, with the settings file as it was `shown`, which has these rules of their own. That
    /// it began is stored before anything is changed.
    pub(super) fn start_turning_on(
        &mut self,
        setup: Setup,
        shown: Option<FileStamp>,
        users_rules: Vec<String>,
    ) {
        let (id, name) = (setup.agent.id.clone(), setup.agent.name.clone());
        if !self.messages.gate.enter() {
            let why = "a newer Witty is taking over. Try again in a moment";
            return self.not_turned_on(&name, why, None);
        }
        let answers = &mut self.messages.answers;
        let before = answers.of(&id).cloned();
        let state = answers.state(&id).filter(|s| *s == ConsentState::Never);
        answers.set(MessagingAnswer {
            state,
            changing: true,
            users_rules: users_rules.clone(),
            ..MessagingAnswer::new(id.clone())
        });
        if let Err(e) = answers.save(Instant::now()) {
            tracing::warn!(adapter = %id, error = %e, "messages are not turned on, for that is not saved");
            self.forget_change(&id, before);
            self.messages.rest();
            return self.not_turned_on(&name, &e.to_string(), None);
        }
        let work = Work::On {
            shown,
            known: users_rules,
        };
        let job = Job {
            before,
            ..Job::new(Running::On, setup)
        };
        self.messages.start(work, job);
    }

    /// The configuration of `id`'s agent is as it was with the answer `before`.
    fn forget_change(&mut self, id: &AdapterId, before: Option<MessagingAnswer>) {
        let answers = &mut self.messages.answers;
        answers.put_back(id, before);
        self.save_later(id);
    }

    /// Saves what the user need not hear of: if that fails, a later start finds a change that is over, and has nothing
    /// to undo.
    fn save_later(&mut self, id: &AdapterId) {
        if let Err(e) = self.messages.answers.save(Instant::now()) {
            tracing::warn!(adapter = %id, error = %e, "the end of a change for messages is not saved yet");
        }
    }

    /// Takes away what turning messages on added for `a`, which the store says is not done yet. If an upgrade holds it up,
    /// the server that goes on does it.
    pub(super) fn start_removal(&mut self, a: &Registered, removal: Removal) {
        if !self.messages.gate.enter() {
            return;
        }
        let process = self.newest_process(&a.id);
        let Some(setup) = self.setup_of(a, process.as_ref()) else {
            tracing::warn!(adapter = %a.id, "nothing to undo the setup for messages with");
            self.messages.rest();
            let left = format!(
                "Witty cannot work out how to remove what it added to its configuration: its MCP server named \
                 {MCP_SERVER_NAME}, and any hook and permissions of its own"
            );
            return self.tell_left(&a.name, &left, removal);
        };
        let keep = self.users_rules(&a.id);
        let job = Job {
            removal,
            ..Job::new(Running::Off, setup)
        };
        self.messages.start(Work::Off { keep }, job);
    }

    /// Messages are off for the agent `name`, and this is `left` of them.
    fn tell_left(&self, name: &str, left: &str, removal: Removal) {
        match removal {
            Removal::Asked => self.notice(format!("Messages are off for {name}, but {left}")),
            Removal::Found => self.notice(format!(
                "An earlier change of {name}'s configuration for messages did not finish. Messages are off, but {left}"
            )),
            Removal::Again => {}
        }
    }

    /// A thread's work ended.
    pub(super) fn on_setup_done(&mut self, done: SetupDone) {
        self.follow_up(done);
        self.messages.rest();
    }

    fn follow_up(&mut self, done: SetupDone) {
        let SetupDone { id, ended } = done;
        let Some(job) = self.messages.jobs.remove(&id) else {
            return;
        };
        let name = job.setup.agent.name.clone();
        if job.off && job.running != Running::Off {
            // Whatever it did goes again. It saw the user's own rules if it came as far as the settings.
            let keep = match ended {
                Ended::On(Ok(users_rules)) => users_rules,
                _ => self.users_rules(&id),
            };
            let off = Job {
                then_ask: job.then_ask,
                ..Job::new(Running::Off, job.setup)
            };
            return self.messages.start(Work::Off { keep }, off);
        }
        match ended {
            Ended::On(Ok(users_rules)) => self.turned_on(job.setup, users_rules),
            Ended::On(Err(Failure { why, left })) => {
                tracing::warn!(adapter = %id, %why, ?left, "messages are not turned on");
                if left.is_none() {
                    self.forget_change(&id, job.before);
                }
                self.not_turned_on(&name, &why, left.as_deref());
                self.announce_messaging_of(&job.setup.agent);
            }
            Ended::Off(result) => {
                let left = result.err();
                if let Some(left) = &left {
                    tracing::warn!(adapter = %id, %left, "messages are off, but not all of it is undone");
                } else {
                    self.messages.answers.all_gone(&id);
                    self.save_later(&id);
                }
                match (job.failure, left) {
                    (Some(why), left) => self.not_turned_on(&name, &why, left.as_deref()),
                    (None, Some(left)) => self.tell_left(&name, &left, job.removal),
                    (None, None) if job.removal == Removal::Asked => {}
                    (None, None) => self.notice(format!(
                        "An earlier change of {name}'s configuration for messages did not finish. What Witty had added \
                         is removed now, and messages are off."
                    )),
                }
                if let Some(window) = job.then_ask {
                    self.ask_messages(&id, window);
                }
            }
            Ended::After(result) => {
                match &result {
                    Ok(()) => self.remember_reload(&id),
                    Err(why) => {
                        tracing::warn!(adapter = %id, %why, "open sessions do not get their tools");
                    }
                }
                self.finish_turning_on(&job.setup.agent);
            }
        }
    }

    fn not_turned_on(&self, name: &str, why: &str, left: Option<&str>) {
        let left = left.map_or_default(|left| format!(". {left}"));
        self.notice(format!(
            "Could not turn on messages for {name}: {why}{left}"
        ));
    }

    /// Everything is done: from now on messages are on, if that can be stored.
    fn turned_on(&mut self, setup: Setup, users_rules: Vec<String>) {
        let id = setup.agent.id.clone();
        let answers = &mut self.messages.answers;
        let unfinished = answers.of(&id).cloned();
        answers.set(MessagingAnswer {
            state: Some(ConsentState::Added),
            set_up: Some(setup.plan.entry.clone()),
            since: self.processes.now(),
            users_rules: users_rules.clone(),
            ..MessagingAnswer::new(id.clone())
        });
        if let Err(e) = answers.save(Instant::now()) {
            tracing::warn!(adapter = %id, error = %e, "messages are not turned on, for that is not saved");
            // The store may hold it all the same.
            self.forget_change(&id, unfinished);
            let undo = Job {
                failure: Some(e.to_string()),
                ..Job::new(Running::Off, setup)
            };
            return self.messages.start(Work::Off { keep: users_rules }, undo);
        }
        let agent = setup.agent.clone();
        if setup.plan.after == AfterSetup::Nothing {
            self.announce_messaging_of(&agent);
            self.finish_turning_on(&agent);
        } else {
            self.messages
                .start(Work::After, Job::new(Running::After, setup));
            self.announce_messaging_of(&agent);
        }
    }

    fn remember_reload(&mut self, id: &AdapterId) {
        let answers = &mut self.messages.answers;
        if let Some(mut a) = answers.of(id).cloned() {
            a.reloaded = true;
            answers.set(a);
            if let Err(e) = answers.save(Instant::now()) {
                tracing::warn!(adapter = %id, error = %e, "the reload for messages is not saved");
            }
        }
    }
}
