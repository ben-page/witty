//! The user's answers about messages between agents (ADR-0022): asking, and turning them on and off.
//!
//! Messages are on for a kind only with a stored yes ([`MessagingAnswer::is_on`]), which is stored only once everything in
//! the agent's configuration is done, and counts at a later start only while it fits (see `messaging_stored`). They are
//! off as soon as the user says so, whatever becomes of the rest: see `messaging_jobs` for that.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, at, never, unbounded};
use witty_core::{
    AdapterId, AgentEvent, AskedIn, ConsentChoiceCore, ConsentState, ForegroundProcess,
    MessagingAnswer, MessagingStore, StoreError, WindowId,
};
use witty_platform::FileStamp;

use super::consent::read_settings;
use super::messaging_answers::Answers;
use super::messaging_gate::Gate;
use super::messaging_jobs::{SetupDone, Threads, threads};
use super::messaging_kinds::Kind;
use super::messaging_setup::Setup;
use super::wake::use_what_is_there;
use super::{HostThread, Registered};
use crate::guard::guarded;

/// How long one command that changes an agent's configuration may take: it can be a slow start of the agent.
const SETUP_LIMIT: Duration = Duration::from_secs(30);

/// A question that waits for the user's answer, with all that the answer allows.
pub(super) struct Question {
    /// Its number, which the answer names.
    number: u64,
    /// Witty asks without being asked to.
    by_itself: bool,
    pub(super) setup: Setup,
    /// The settings file as it was, if one changes.
    pub(super) shown: Option<FileStamp>,
    /// The rules in it that are the user's own.
    pub(super) users_rules: Vec<String>,
}

/// All that the host knows about the user's answers.
pub(super) struct Messages {
    pub(super) answers: Answers,
    questions: HashMap<AdapterId, Question>,
    last_number: u64,
    /// The kinds that the user was asked about by the host itself in this run, or said "Not now" to.
    offered: HashSet<AdapterId>,
    /// What runs and what waits, for each kind.
    pub(super) kinds: HashMap<AdapterId, Kind>,
    pub(super) last_job: u64,
    pub(super) done: (Sender<SetupDone>, Receiver<SetupDone>),
    pub(super) gate: Arc<Gate>,
    pub(super) threads: Threads,
    /// The kinds of which an agent that was opened gave another chance to finish an earlier change.
    pub(super) tried: HashSet<AdapterId>,
}

impl Messages {
    pub(super) fn new(
        store: Box<dyn MessagingStore>,
        save_retry: Duration,
        gate: Arc<Gate>,
    ) -> Self {
        Self {
            answers: Answers::new(store, save_retry),
            questions: HashMap::new(),
            last_number: 0,
            offered: HashSet::new(),
            kinds: HashMap::new(),
            last_job: 0,
            done: unbounded(),
            gate,
            threads: threads(),
            tried: HashSet::new(),
        }
    }

    /// Whether agents of `id` may exchange messages.
    pub(super) fn on(&self, id: &AdapterId) -> bool {
        self.answers.is_on(id)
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
        !self.questions.is_empty() || self.is_working()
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
        self.cancel();
        self.save_again();
    }
}

/// Why no question can be put.
#[derive(Debug, thiserror::Error)]
pub(super) enum NoQuestion {
    /// The kind has no part in messages now.
    #[error("this Witty cannot be found by an agent")]
    CannotNow,
    /// Its settings cannot be changed.
    #[error("{0}")]
    Settings(String),
}

impl HostThread {
    /// The user wants messages for the agents of `id`: asks them in `window`.
    pub(super) fn ask_messages(&mut self, id: &AdapterId, window: WindowId) {
        let Some(a) = self.with_messages(id) else {
            return;
        };
        if !self.messages.ask_later(id, window)
            && !self.messages.on(id)
            && let Err(why) = self.put_question(&a, AskedIn::Window(window))
        {
            self.notice(format!("Could not turn on messages for {}: {why}", a.name));
        }
        self.announce_messaging_of(&a);
    }

    /// The registered agent `id`, if it can exchange messages and the answers are this server's.
    fn with_messages(&self, id: &AdapterId) -> Option<Registered> {
        if !self.messages.answers.are_used() {
            tracing::warn!(adapter = %id, "another server has the answers about messages; ignored");
            return None;
        }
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
        let known = self.users_rules(&a.id);
        let shown = settings.as_ref().map(|s| {
            let (current, stamp) = read_settings(Path::new(&s.path))
                .map_err(|e| format!("cannot read {}: {e}", s.path))?;
            // What would be refused later is not worth a question.
            let fits = guarded("messages settings", || {
                let settings = a.adapter.messaging()?.settings()?;
                let added = settings.add(current.as_deref());
                Some(added.map(|_| settings.users_rules(current.as_deref(), &known)))
            });
            match fits.flatten() {
                Some(Ok(rules)) => Ok((stamp, rules, current.is_some())),
                Some(Err(e)) => Err(format!("{}: {e}", s.path)),
                None => Err("the adapter failed".to_owned()),
            }
        });
        let shown = shown.transpose().map_err(NoQuestion::Settings)?;
        let (shown, users_rules, file_exists) = shown
            .map_or((None, known, false), |(s, rules, exists)| {
                (Some(s), rules, exists)
            });
        let command = setup.shown(&setup.plan.commands.add);
        self.messages.last_number += 1;
        let number = self.messages.last_number;
        self.messages.questions.insert(
            a.id.clone(),
            Question {
                number,
                by_itself: matches!(ask, AskedIn::Terminal(_)),
                setup,
                shown,
                users_rules,
            },
        );
        // The two never stand side by side. That one is asked again when its agent is next found.
        self.consent.dropped(&a.id);
        self.sink.event(AgentEvent::MessagesConsentNeeded {
            ask,
            adapter: a.id.clone(),
            agent_name: a.name.clone(),
            again: self.messages.answers.again(&a.id),
            question: number,
            command,
            settings,
            file_exists,
        });
        Ok(())
    }

    /// All that turning messages on or off takes for `a`. The commands get the server's environment, for the settings
    /// file is the one that the server's names, and the `PATH` of the agent: that has the agent's program.
    pub(super) fn setup_of(
        &self,
        a: &Registered,
        process: Option<&ForegroundProcess>,
    ) -> Option<Setup> {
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
    /// waits, and does what that one showed. "Not now" and "Never" only ever do less, so they count either way: a
    /// "Never" that comes once messages are on, or are being turned on, turns them off.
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
                    // If it fails, they are told and not asked again by itself.
                    self.messages.offered.insert(id.clone());
                    self.messages.turn_on_next(id, q);
                } else {
                    tracing::warn!(adapter = %id, "Add for another question about messages ignored");
                }
            }
            ConsentChoiceCore::NotNow => {
                self.messages.offered.insert(id.clone());
            }
            ConsentChoiceCore::Never => self.refuse(&a),
        }
        self.go_on(id);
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
            let question = self.messages.questions.remove(id);
            // One that the user asked for is no offer, and brings none back.
            if question.is_some_and(|q| q.by_itself) {
                self.messages.offered.remove(id);
            }
            self.go_on(id);
        }
    }

    pub(super) fn users_rules(&self, id: &AdapterId) -> Vec<String> {
        let answer = self.messages.answers.of(id);
        answer.map_or_else(Vec::new, |a| a.users_rules.clone())
    }

    /// `changing`: something of Witty's can still be in the agent's configuration.
    fn remember_never(&mut self, id: &AdapterId, changing: bool) -> Result<(), StoreError> {
        let answers = &mut self.messages.answers;
        let answer = MessagingAnswer {
            state: Some(ConsentState::Never),
            changing,
            users_rules: answers
                .of(id)
                .map_or_else(Vec::new, |a| a.users_rules.clone()),
            ..MessagingAnswer::new(id.clone())
        };
        answers.set(answer);
        answers.save(Instant::now()).inspect_err(|e| {
            tracing::warn!(adapter = %id, error = %e, "an answer about agent messages is not saved");
        })
    }

    /// The user turned messages off for the agents of `id`.
    pub(super) fn turn_messages_off(&mut self, id: &AdapterId) {
        let Some(a) = self.with_messages(id) else {
            return;
        };
        if self.messages.answers.may_have_left(id) {
            self.refuse(&a);
        } else {
            // The last save may have failed.
            self.messages.save_again();
            self.messages.turn_off_next(id, false);
            self.announce_messaging_of(&a);
        }
        self.messages.questions.remove(id);
        self.go_on(id);
    }

    /// The user wants no messages for `a`: they are off at once, and what turning them on added goes afterwards. The
    /// wakes that wait are dropped without a word, as the server forgets them when it hears of it.
    fn refuse(&mut self, a: &Registered) {
        let left = self.messages.answers.may_have_left(&a.id);
        self.drop_wakes(&a.id);
        if let Err(e) = self.remember_never(&a.id, left) {
            let (name, restart) = (&a.name, "after the server restarts");
            self.notice(if self.messages.answers.may_be_stored_as_on(&a.id) {
                format!("Could not save that messages are off for {name}; they may be on again {restart}: {e}")
            } else {
                format!("Could not save your answer for {name}; Witty may ask again {restart}: {e}")
            });
        }
        self.messages.turn_off_next(&a.id, left);
        self.announce_messaging_of(a);
        self.report_restarts(&a.id);
    }
}
