//! Carrying out what the user said about messages between agents (ADR-0022): the threads that change an agent's
//! configuration, one at a time for each kind, and what follows when one ends.

use std::thread;
use std::time::Instant;

use witty_core::{AdapterId, AfterSetup, ConsentState, MCP_SERVER_NAME, MessagingAnswer, WindowId};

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
}

/// A thread's work that ended.
pub(super) struct SetupDone {
    id: AdapterId,
    ended: Ended,
}

impl Messages {
    /// Starts `work` for the kind of `setup` on a thread of its own.
    pub(super) fn start(
        &mut self,
        running: Running,
        setup: Setup,
        work: Work,
        then_ask: Option<WindowId>,
        failure: Option<String>,
    ) {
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
        let spawned = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                let ended =
                    guarded("messages setup", || on_thread.carry_out(work)).unwrap_or(panicked);
                let _ = done.send(SetupDone {
                    id: thread_id,
                    ended,
                });
            });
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
        self.jobs.insert(
            id,
            Job {
                running,
                setup,
                off: false,
                then_ask,
                failure,
            },
        );
    }
}

impl HostThread {
    /// Takes away what turning messages on added for `a`.
    pub(super) fn start_removal(&mut self, a: &Registered) {
        let process = self.newest_process(&a.id);
        let Some(setup) = self.setup_of(a, process.as_ref()) else {
            tracing::warn!(adapter = %a.id, "nothing to undo the setup for messages with");
            self.notice(format!(
                "Messages are off for {}, but Witty cannot work out how to remove what it added to its configuration: \
                 its MCP server named {MCP_SERVER_NAME}, and any hook and permissions of its own",
                a.name
            ));
            return;
        };
        let keep = self.users_rules(&a.id);
        self.messages
            .start(Running::Off, setup, Work::Off { keep }, None, None);
    }

    /// A thread's work ended.
    pub(super) fn on_setup_done(&mut self, done: SetupDone) {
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
            let setup = job.setup;
            let work = Work::Off { keep };
            self.messages
                .start(Running::Off, setup, work, job.then_ask, None);
            return;
        }
        match ended {
            Ended::On(Ok(users_rules)) => self.turned_on(job.setup, users_rules),
            Ended::On(Err(Failure { why, left })) => {
                tracing::warn!(adapter = %id, %why, ?left, "messages are not turned on");
                self.not_turned_on(&name, &why, left.as_deref());
                self.announce_messaging_of(&job.setup.agent);
            }
            Ended::Off(result) => {
                let left = result.err();
                if let Some(left) = &left {
                    tracing::warn!(adapter = %id, %left, "messages are off, but not all of it is undone");
                }
                match (job.failure, left) {
                    (Some(why), left) => self.not_turned_on(&name, &why, left.as_deref()),
                    (None, Some(left)) => {
                        self.notice(format!("Messages are off for {name}, but {left}"));
                    }
                    (None, None) => {}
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
        let before = answers.of(&id).cloned();
        answers.set(MessagingAnswer {
            adapter: id.clone(),
            state: ConsentState::Added,
            since: self.processes.now(),
            reloaded: false,
            users_rules: users_rules.clone(),
        });
        if let Err(e) = answers.save(Instant::now()) {
            tracing::warn!(adapter = %id, error = %e, "messages are not turned on, for that is not saved");
            answers.put_back(&id, before);
            // The store may hold it all the same.
            let _again_later = answers.save(Instant::now());
            let work = Work::Off { keep: users_rules };
            self.messages
                .start(Running::Off, setup, work, None, Some(e.to_string()));
            return;
        }
        let agent = setup.agent.clone();
        if setup.plan.after == AfterSetup::Nothing {
            self.announce_messaging_of(&agent);
            self.finish_turning_on(&agent);
        } else {
            self.messages
                .start(Running::After, setup, Work::After, None, None);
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
