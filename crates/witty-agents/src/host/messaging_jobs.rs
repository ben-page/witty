//! Carrying out what the user said about messages between agents (ADR-0022): the threads that change an agent's
//! configuration, and what follows when one ends.
//! What waits for that is in `messaging_kinds`.

use std::io;
use std::thread;
use std::time::Instant;

use witty_core::{AdapterId, AfterSetup, ConsentState, MCP_SERVER_NAME, MessagingAnswer};

use super::messaging_consent::{Messages, Question};
use super::messaging_gate::Pass;
use super::messaging_kinds::{Doing, Job, Removal, Then};
use super::messaging_setup::{Ended, Failure, Setup, Work};
use super::wake::THREAD_NAME;
use super::{HostThread, Registered};
use crate::guard::guarded;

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
    pub(super) id: AdapterId,
    pub(super) number: u64,
    pub(super) ended: Ended,
}

impl Messages {
    /// Starts `work` on a thread of its own.
    fn start(&mut self, work: Work, doing: Doing, setup: Setup, pass: Pass) {
        self.last_job += 1;
        let number = self.last_job;
        let id = setup.agent.id.clone();
        let failed = |why: &str| match &doing {
            Doing::On { .. } => Ended::On(Err(Failure {
                why: why.to_owned(),
                left: Some(setup.all_left("Witty did not finish")),
            })),
            Doing::Off(_) => Ended::Off(Err(setup.all_left(why))),
            Doing::After => Ended::After(Err(why.to_owned())),
        };
        let panicked = failed("an internal error");
        let (of, done, on_thread) = (id.clone(), self.done.0.clone(), setup.clone());
        let spawned = (self.threads)(Box::new(move || {
            let ended = guarded("messages setup", || on_thread.carry_out(work)).unwrap_or(panicked);
            let _ = done.send(SetupDone {
                id: of,
                number,
                ended,
            });
        }));
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "no thread to set up an agent for messages");
            let why = "Witty could not start a thread for it";
            let ended = match &doing {
                Doing::On { .. } => Ended::On(Err(Failure::clean(why))),
                _ => failed(why),
            };
            let id = id.clone();
            let _ = self.done.0.send(SetupDone { id, number, ended });
        }
        self.kind(&id).job = Some(Job {
            number,
            doing,
            setup,
            pass,
        });
    }
}

impl HostThread {
    /// Goes on with what waits for the agents of `id`, until something runs for them or the user has to answer.
    pub(super) fn go_on(&mut self, id: &AdapterId) {
        while self.begin_next(id) {}
        if self.messages.is_change_news(id)
            && let Some(a) = self.adapters.iter().find(|a| a.id == *id).cloned()
        {
            self.announce_messaging_of(&a);
        }
    }

    /// Whether the next may follow at once.
    fn begin_next(&mut self, id: &AdapterId) -> bool {
        if self.messages.is_asking(id) {
            return false;
        }
        let kind = self.messages.kind(id);
        if kind.job.is_some() {
            return false;
        }
        if let (None, Some(Then::Ask(window))) = (&kind.undo, &kind.then) {
            let window = *window;
            kind.then = None;
            self.ask_messages(id, window);
            return false;
        }
        if kind.is_quiet() {
            return false;
        }
        // An upgrade that did not happen lets them go on, and after one that did the new server does.
        let Some(pass) = self.messages.gate.enter() else {
            return false;
        };
        let kind = self.messages.kind(id);
        let (undo, used) = (kind.undo.take(), kind.used.take());
        match kind.then.take_if(|t| matches!(t, Then::On(_))) {
            // It looks for itself what is there.
            Some(Then::On(question)) => self.start_turning_on(*question, undo, pass),
            _ => {
                if let Some(removal) = undo {
                    self.start_removal(id, removal, used, pass);
                }
            }
        }
        true
    }

    /// The user said yes to `question`. That it began is stored before anything is changed.
    fn start_turning_on(&mut self, question: Question, undo: Option<Removal>, pass: Pass) {
        let Question {
            setup,
            shown,
            users_rules,
            ..
        } = question;
        let (id, name) = (setup.agent.id.clone(), setup.agent.name.clone());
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
            self.messages.kind(&id).undo = undo;
            return self.not_turned_on(&name, &e.to_string(), None);
        }
        let work = Work::On {
            shown,
            known: users_rules,
        };
        let doing = Doing::On { before, undo };
        self.messages.start(work, doing, setup, pass);
    }

    /// The configuration of `id`'s agent is as it was with the answer `before`.
    fn forget_change(&mut self, id: &AdapterId, before: Option<MessagingAnswer>) {
        self.messages.answers.put_back(id, before);
        self.save_later(id);
    }

    /// Saves what the user need not hear of: if that fails, a later start finds a change that is over, and has nothing
    /// to undo.
    pub(super) fn save_later(&mut self, id: &AdapterId) {
        if let Err(e) = self.messages.answers.save(Instant::now()) {
            tracing::warn!(adapter = %id, error = %e, "the end of a change for messages is not saved yet");
        }
    }

    /// Takes away what turning messages on added for `id`, which the store says is not done yet, with what the job
    /// before `used`, or else with what there is now.
    fn start_removal(&mut self, id: &AdapterId, removal: Removal, used: Option<Setup>, pass: Pass) {
        let Some(a) = self.adapters.iter().find(|a| a.id == *id).cloned() else {
            return;
        };
        let now = || self.setup_of(&a, self.newest_process(id).as_ref());
        let Some(setup) = used.or_else(now) else {
            tracing::warn!(adapter = %id, "nothing to undo the setup for messages with");
            let left = format!(
                "Witty cannot work out how to remove what it added to its configuration: its MCP server named \
                 {MCP_SERVER_NAME}, and any hook and permissions of its own"
            );
            return self.removed(&a, removal, Some(&left));
        };
        let keep = self.users_rules(id);
        let work = Work::Off { keep };
        self.messages.start(work, Doing::Off(removal), setup, pass);
    }

    /// A removal for `a` ended, and this is `left` of what Witty added.
    fn removed(&mut self, a: &Registered, removal: Removal, left: Option<&str>) {
        let name = &a.name;
        let answers = &mut self.messages.answers;
        let was_told = answers.of(&a.id).is_some_and(|a| a.told);
        if let Some(left) = left {
            tracing::warn!(adapter = %a.id, %left, "messages are off, but not all of it is undone");
            answers.note_told(&a.id);
        } else {
            answers.all_gone(&a.id);
        }
        self.save_later(&a.id);
        let unfinished =
            format!("An earlier change of {name}'s configuration for messages did not finish.");
        self.notice(match (removal, left) {
            (Removal::Failed(why), left) => return self.not_turned_on(name, &why, left),
            (Removal::Asked, None) => return,
            (Removal::Asked, Some(left)) => format!("Messages are off for {name}, but {left}"),
            (Removal::Unfinished, None) if was_told => {
                format!("Witty removed what it had left in {name}'s configuration for messages.")
            }
            (Removal::Unfinished, Some(_)) if was_told => return,
            // A command of the server before may still run, so this does not say that nothing is there.
            (Removal::Unfinished, None) => {
                format!("{unfinished} Witty removed what it found of it, and messages are off.")
            }
            (Removal::Unfinished, Some(left)) => {
                format!("{unfinished} Messages are off, but {left}")
            }
        });
    }

    /// A thread's work ended.
    pub(super) fn on_setup_done(&mut self, done: SetupDone) {
        let SetupDone { id, number, ended } = done;
        let kind = self.messages.kind(&id);
        let Some(job) = kind.job.take_if(|j| j.number == number) else {
            tracing::warn!(adapter = %id, number, "the end of another setup ignored");
            return;
        };
        let Job {
            doing, setup, pass, ..
        } = job;
        let is_off = kind.undo.is_some();
        match (doing, ended) {
            (Doing::On { .. } | Doing::After, ended) if is_off => {
                // Whatever it did goes again. It saw the user's own rules if it came as far as the settings.
                if let Ended::On(Ok(rules)) = ended {
                    self.messages.answers.note_users_rules(&id, rules);
                }
            }
            (_, Ended::On(Ok(users_rules))) => {
                if self.turned_on(&setup, users_rules) {
                    let agent = setup.agent.clone();
                    self.messages.start(Work::After, Doing::After, setup, pass);
                    return self.announce_messaging_of(&agent);
                }
            }
            (doing, Ended::On(Err(Failure { why, left }))) => {
                tracing::warn!(adapter = %id, %why, ?left, "messages are not turned on");
                if left.is_some() {
                    self.messages.answers.note_told(&id);
                    self.save_later(&id);
                } else if let Doing::On { before, undo } = doing {
                    self.forget_change(&id, before);
                    self.messages.kind(&id).undo = undo;
                }
                self.not_turned_on(&setup.agent.name, &why, left.as_deref());
                self.announce_messaging_of(&setup.agent);
            }
            (doing, Ended::Off(result)) => {
                let removal = match doing {
                    Doing::Off(removal) => removal,
                    _ => Removal::Asked,
                };
                self.removed(&setup.agent, removal, result.err().as_deref());
            }
            (_, Ended::After(result)) => {
                match &result {
                    Ok(()) => self.remember_reload(&id),
                    Err(why) => {
                        tracing::warn!(adapter = %id, %why, "open sessions do not get their tools");
                    }
                }
                self.finish_turning_on(&setup.agent);
            }
        }
        let kind = self.messages.kind(&id);
        kind.used = kind.undo.is_some().then_some(setup);
        self.go_on(&id);
        // Only now, so that no upgrade comes between the two.
        drop(pass);
        self.offer_messages(None);
    }

    fn not_turned_on(&self, name: &str, why: &str, left: Option<&str>) {
        let left = left.map_or_default(|left| format!(". {left}"));
        self.notice(format!(
            "Could not turn on messages for {name}: {why}{left}"
        ));
    }

    /// Everything is done: from now on messages are on, if that can be stored. Whether something follows.
    fn turned_on(&mut self, setup: &Setup, users_rules: Vec<String>) -> bool {
        let id = &setup.agent.id;
        let answers = &mut self.messages.answers;
        let unfinished = answers.of(id).cloned();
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
            self.forget_change(id, unfinished);
            self.messages.answers.note_users_rules(id, users_rules);
            self.messages.kind(id).undo = Some(Removal::Failed(e.to_string()));
            return false;
        }
        if setup.plan.after != AfterSetup::Nothing {
            return true;
        }
        self.announce_messaging_of(&setup.agent);
        self.finish_turning_on(&setup.agent);
        false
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
