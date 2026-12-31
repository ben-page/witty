//! The user's answers about messages between agents (ADR-0022): asking, and turning them on and off.
//!
//! Messages are on for a kind only with a stored [`ConsentState::Added`], which is stored only once everything in the
//! agent's configuration is done. They are off as soon as the user says so, whatever becomes of the rest. The commands
//! and the settings file are changed on a thread of their own (see `messaging_setup`), one at a time for each kind.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, at, never, unbounded};
use witty_core::{
    AdapterId, AfterSetup, AgentEvent, AskedIn, ConsentChoiceCore, ConsentState, ForegroundProcess,
    MCP_SERVER_NAME, MessagingAnswer, MessagingStore, StoreError, WindowId,
};
use witty_platform::FileStamp;

use super::consent::read_settings;
use super::messaging_answers::Answers;
use super::messaging_setup::{Ended, Failure, Setup, Work};
use super::wake::{THREAD_NAME, use_what_is_there};
use super::{HostThread, Registered};
use crate::guard::guarded;

/// How long one command that changes an agent's configuration may take: it can be a slow start of the agent.
const SETUP_LIMIT: Duration = Duration::from_secs(30);

/// A question that waits for the user's answer, with all that the answer allows.
struct Question {
    /// Its number, which the answer names.
    number: u64,
    setup: Setup,
    /// The settings file as it was, if one changes.
    shown: Option<FileStamp>,
}

/// What runs for a kind.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Running {
    On,
    Off,
    /// Messages are on, and what follows is not done yet.
    After,
}

struct Job {
    running: Running,
    setup: Setup,
    /// The user turned them off meanwhile.
    off: bool,
    /// They want them on again, and are asked in this window once all is off.
    then_ask: Option<WindowId>,
    /// Why they could not be turned on, while what was done for it is undone.
    failure: Option<String>,
}

/// A thread's work that ended.
pub(super) struct SetupDone {
    id: AdapterId,
    ended: Ended,
}

/// All that the host knows about the user's answers.
pub(super) struct Messages {
    answers: Answers,
    questions: HashMap<AdapterId, Question>,
    last_number: u64,
    /// The kinds that the user was asked about by the host itself in this run, or said "Not now" to.
    offered: HashSet<AdapterId>,
    jobs: HashMap<AdapterId, Job>,
    done: (Sender<SetupDone>, Receiver<SetupDone>),
}

impl Messages {
    pub(super) fn new(store: Box<dyn MessagingStore>, save_retry: Duration) -> Self {
        Self {
            answers: Answers::new(store, save_retry),
            questions: HashMap::new(),
            last_number: 0,
            offered: HashSet::new(),
            jobs: HashMap::new(),
            done: unbounded(),
        }
    }

    /// Whether agents of `id` may exchange messages.
    pub(super) fn on(&self, id: &AdapterId) -> bool {
        self.answers.state(id) == Some(ConsentState::Added)
    }

    pub(super) fn state(&self, id: &AdapterId) -> Option<ConsentState> {
        self.answers.state(id)
    }

    /// The user's answer about `id`, with what is known about it.
    pub(super) fn answer(&self, id: &AdapterId) -> Option<&MessagingAnswer> {
        self.answers.of(id)
    }

    /// Whether the user is asked about any kind, or one is being set up.
    pub(super) fn is_busy(&self) -> bool {
        !self.questions.is_empty() || !self.jobs.is_empty()
    }

    /// Whether what follows turning messages on for `id` still runs.
    pub(super) fn is_reloading(&self, id: &AdapterId) -> bool {
        self.jobs
            .get(id)
            .is_some_and(|j| j.running == Running::After)
    }

    /// Whether the user was asked about `id` in this run without asking for it, or said "Not now".
    pub(super) fn was_offered(&self, id: &AdapterId) -> bool {
        self.offered.contains(id)
    }

    pub(super) fn note_offer(&mut self, id: AdapterId) {
        self.offered.insert(id);
    }

    /// Whether the user is asked about messages for `id`.
    pub(super) fn is_asking(&self, id: &AdapterId) -> bool {
        self.questions.contains_key(id)
    }

    /// Where the threads' ends arrive, for [`HostThread::on_setup_done`].
    pub(super) fn done(&self) -> Receiver<SetupDone> {
        self.done.1.clone()
    }

    /// Fires when answers are to be saved again.
    pub(super) fn save_due(&self) -> Receiver<Instant> {
        self.answers.save_due().map_or_else(never, at)
    }

    /// Saves again what could not be saved. The user was told the first time.
    pub(super) fn save_again(&mut self) {
        if self.answers.save_due().is_none() {
            return;
        }
        match self.answers.save(Instant::now()) {
            Ok(()) => tracing::info!("the answers about agent messages are saved now"),
            Err(e) => {
                tracing::debug!(error = %e, "the answers about agent messages are still not saved");
            }
        }
    }

    /// The host ends: nothing more is started, and what is not saved is saved now or never.
    pub(super) fn stop(&mut self) {
        for job in self.jobs.values() {
            job.setup.cancelled.store(true, Ordering::Relaxed);
        }
        self.save_again();
    }

    /// Starts `work` for the kind of `setup` on a thread of its own.
    fn start(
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

/// Why no question can be put.
pub(super) enum NoQuestion {
    /// The kind has no part in messages now.
    CannotNow,
    /// Its settings cannot be changed.
    Settings(String),
}

impl HostThread {
    /// The user wants messages for the agents of `id`: asks them in `window`.
    pub(super) fn ask_messages(&mut self, id: &AdapterId, window: WindowId) {
        let Some(a) = self.with_messages(id) else {
            return;
        };
        if let Some(job) = self.messages.jobs.get_mut(id) {
            if job.running == Running::Off || job.off {
                job.then_ask = Some(window);
            }
        } else if !self.messages.on(id)
            && let Err(why) = self.put_question(&a, AskedIn::Window(window))
        {
            let why = match why {
                NoQuestion::CannotNow => "this Witty cannot be found by an agent".to_owned(),
                NoQuestion::Settings(why) => why,
            };
            self.notice(format!("Could not turn on messages for {}: {why}", a.name));
        }
        self.announce_messaging_of(&a);
    }

    /// The registered agent `id`, if it can exchange messages.
    fn with_messages(&self, id: &AdapterId) -> Option<Registered> {
        let found = self.adapters.iter().find(|a| a.id == *id);
        let a = found.filter(|a| a.messaging.is_some()).cloned();
        if a.is_none() {
            tracing::warn!(adapter = %id, "messages for an agent without them ignored");
        }
        a
    }

    pub(super) fn notice(&self, text: String) {
        self.sink.event(AgentEvent::Notice(text));
    }

    /// Asks about messages for `a`, in the place of an earlier question about it.
    pub(super) fn put_question(&mut self, a: &Registered, ask: AskedIn) -> Result<(), NoQuestion> {
        let process = self.newest_process(&a.id);
        let setup = self
            .setup_of(a, process.as_ref())
            .ok_or(NoQuestion::CannotNow)?;
        let settings = setup.plan.settings.clone();
        let shown = settings.as_ref().map(|s| {
            let (current, stamp) = read_settings(Path::new(&s.path))
                .map_err(|e| format!("cannot read {}: {e}", s.path))?;
            // What would be refused later is not worth a question.
            let fits = guarded("messages settings", || {
                Some(a.adapter.messaging()?.settings()?.add(current.as_deref()))
            });
            match fits.flatten() {
                Some(Ok(_)) => Ok(stamp),
                Some(Err(e)) => Err(format!("{}: {e}", s.path)),
                None => Err("the adapter failed".to_owned()),
            }
        });
        let shown = shown.transpose().map_err(NoQuestion::Settings)?;
        let command = setup.shown(&setup.plan.commands.add);
        self.messages.last_number += 1;
        let number = self.messages.last_number;
        self.messages.questions.insert(
            a.id.clone(),
            Question {
                number,
                setup,
                shown,
            },
        );
        // The two never stand side by side. That one is asked again when its agent is next found.
        self.consent.dropped(&a.id);
        self.sink.event(AgentEvent::MessagesConsentNeeded {
            ask,
            adapter: a.id.clone(),
            agent_name: a.name.clone(),
            question: number,
            command,
            settings,
        });
        Ok(())
    }

    /// All that turning messages on or off takes for `a`. The commands get the server's environment, for the settings
    /// file is the one that the server's names, and the `PATH` of the agent: that has the agent's program.
    fn setup_of(&self, a: &Registered, process: Option<&ForegroundProcess>) -> Option<Setup> {
        let mut plan =
            guarded("messages setup", || a.adapter.messaging()?.setup(process)).flatten()?;
        let commands = &mut plan.commands;
        for argv in [&mut commands.add, &mut commands.check, &mut commands.remove] {
            use_what_is_there(argv);
        }
        let mut env = self.wakes.own_env();
        let named = guarded("process_env", || a.adapter.process_env()).unwrap_or_default();
        env.retain(|(k, v)| !(v.is_empty() && named.contains(&k.as_str())));
        if let Some(path) = process.and_then(|p| self.processes.env_var(p.pid, "PATH")) {
            env.retain(|(k, _)| k != "PATH");
            env.push(("PATH".to_owned(), path));
        }
        Some(Setup {
            agent: a.clone(),
            plan,
            env,
            named,
            runner: self.wakes.runner(),
            limit: SETUP_LIMIT,
            cancelled: Arc::new(AtomicBool::new(false)),
        })
    }

    /// The user's answer to question `number` about messages for `id`. `Add` is honoured only for the question that
    /// waits, and does what that one showed. "Not now" and "Never" only ever do less, so they count either way.
    pub(super) fn on_messages_consent(
        &mut self,
        id: &AdapterId,
        number: u64,
        choice: ConsentChoiceCore,
    ) {
        let Some(a) = self.with_messages(id) else {
            return;
        };
        let answered = self
            .messages
            .questions
            .get(id)
            .is_some_and(|q| q.number == number);
        let question = answered
            .then(|| self.messages.questions.remove(id))
            .flatten();
        match choice {
            ConsentChoiceCore::Add => {
                if let Some(q) = question {
                    let known = self.users_rules(id);
                    let work = Work::On {
                        shown: q.shown,
                        known,
                    };
                    self.messages.start(Running::On, q.setup, work, None, None);
                } else {
                    tracing::warn!(adapter = %id, "Add for another question about messages ignored");
                }
            }
            ConsentChoiceCore::NotNow => {
                self.messages.offered.insert(id.clone());
            }
            // Once they are on, they are turned off with `turn_messages_off` only.
            ConsentChoiceCore::Never
                if self.messages.on(id) || self.messages.jobs.contains_key(id) => {}
            ConsentChoiceCore::Never => {
                if let Err(e) = self.remember_never(id) {
                    self.notice(format!(
                        "Could not save your answer for {}; Witty may ask again after the server restarts: {e}",
                        a.name
                    ));
                }
            }
        }
        self.offer_messages(None);
    }

    /// The server dropped the question: no window could show it. It counts as not asked.
    pub(super) fn messages_consent_dropped(&mut self, id: &AdapterId, number: u64) {
        if self
            .messages
            .questions
            .get(id)
            .is_some_and(|q| q.number == number)
        {
            self.messages.questions.remove(id);
            self.messages.offered.remove(id);
        }
    }

    fn users_rules(&self, id: &AdapterId) -> Vec<String> {
        let answer = self.messages.answers.of(id);
        answer.map_or_else(Vec::new, |a| a.users_rules.clone())
    }

    fn remember_never(&mut self, id: &AdapterId) -> Result<(), StoreError> {
        let answers = &mut self.messages.answers;
        let answer = MessagingAnswer {
            adapter: id.clone(),
            state: ConsentState::Never,
            since: None,
            reloaded: false,
            users_rules: answers
                .of(id)
                .map_or_else(Vec::new, |a| a.users_rules.clone()),
        };
        answers.set(answer);
        answers.save(Instant::now()).inspect_err(|e| {
            tracing::warn!(adapter = %id, error = %e, "an answer about agent messages is not saved");
        })
    }

    /// The user turned messages off for the agents of `id`: they are off at once, and what turning them on added goes
    /// afterwards. The wakes that wait are dropped without a word, as the server forgets them when it hears of it.
    pub(super) fn turn_messages_off(&mut self, id: &AdapterId) {
        let Some(a) = self.with_messages(id) else {
            return;
        };
        self.messages.questions.remove(id);
        let was_on = self.messages.on(id);
        let running = self.messages.jobs.get_mut(id).map(|job| {
            job.then_ask = None;
            if job.running != Running::Off {
                job.off = true;
                job.setup.cancelled.store(true, Ordering::Relaxed);
            }
            job.running
        });
        if was_on || running == Some(Running::On) {
            self.drop_wakes(id);
            if let Err(e) = self.remember_never(id) {
                self.notice(format!(
                    "Could not save that messages are off for {}; they may be on again after the server restarts: {e}",
                    a.name
                ));
            }
        } else {
            // The last save may have failed.
            self.messages.save_again();
        }
        if was_on && running.is_none() {
            self.start_removal(&a);
        }
        self.announce_messaging_of(&a);
        self.report_restarts(id);
    }

    /// Takes away what turning messages on added for `a`.
    fn start_removal(&mut self, a: &Registered) {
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
