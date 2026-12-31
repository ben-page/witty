//! The user's answers about messages between agents, and saving them until it works: a "No" that is lost would be a "Yes"
//! after a restart.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use witty_core::messaging::AgentProcess;
use witty_core::{
    AdapterId, AskedAgain, ConsentState, MessagingAnswer, MessagingAnswers, MessagingStore,
    StoreError,
};

/// The first pause before answers that could not be saved are saved again, by default. Each later one is twice as long.
pub(super) const SAVE_RETRY: Duration = Duration::from_secs(5);
/// The longest such pause, as a multiple of the first: an hour or so.
const MAX_PAUSES: u32 = 512;

/// Whose the store is. An upgrade has two servers, and only one of them uses it at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    /// The older server's: it is not touched yet.
    Later,
    Now,
    /// The newer server's: it is not touched any more.
    Over,
}

/// The user's answers, as they are stored or will be.
pub(super) struct Answers {
    store: Box<dyn MessagingStore>,
    used: Use,
    items: Vec<MessagingAnswer>,
    /// The kinds about which a yes came as an upgrade began, and of which the user was not told yet.
    missed: Vec<AdapterId>,
    /// Why a yes stopped counting in this run.
    doubts: HashMap<AdapterId, AskedAgain>,
    /// Whether the store was read. Until it was, what it holds must not be written over.
    loaded: bool,
    /// The kinds that are on by what the store holds, which a save that fails does not change.
    stored_on: HashSet<AdapterId>,
    /// When to save again what could not be saved, and the pause before that.
    again: Option<(Instant, Duration)>,
    first_pause: Duration,
}

impl Answers {
    /// Nothing is read until [`take`](Self::take).
    pub(super) fn new(store: Box<dyn MessagingStore>, first_pause: Duration) -> Self {
        Self {
            store,
            used: Use::Later,
            items: Vec::new(),
            missed: Vec::new(),
            doubts: HashMap::new(),
            loaded: false,
            stored_on: HashSet::new(),
            again: None,
            first_pause,
        }
    }

    /// The store is this server's from now on: reads it. Whose last save it was; `None` if it says nothing of that.
    pub(super) fn take(&mut self) -> Option<AgentProcess> {
        self.used = Use::Now;
        self.load(false).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "the answers about agent messages are not loaded; they stay off");
            None
        })
    }

    /// Whether the store is this server's.
    pub(super) fn are_used(&self) -> bool {
        self.used == Use::Now
    }

    /// Reads the store. An answer given since stands. `late`, no other yes counts: messages were off until now, and
    /// nobody looked whether it fits.
    fn load(&mut self, late: bool) -> Result<Option<AgentProcess>, StoreError> {
        let stored = self.store.load()?;
        self.loaded = true;
        self.stored_on = on_by(&stored.items);
        for id in stored.missed {
            if !self.missed.contains(&id) {
                self.missed.push(id);
            }
        }
        for item in stored.items {
            if self.of(&item.adapter).is_none() {
                let id = item.adapter.clone();
                self.items.push(item);
                if late {
                    self.doubt(&id);
                }
            }
        }
        Ok(stored.handed_over_by)
    }

    pub(super) fn of(&self, id: &AdapterId) -> Option<&MessagingAnswer> {
        self.items.iter().find(|a| a.adapter == *id)
    }

    pub(super) fn state(&self, id: &AdapterId) -> Option<ConsentState> {
        self.of(id).and_then(|a| a.state)
    }

    /// Whether messages are on for `id`.
    pub(super) fn is_on(&self, id: &AdapterId) -> bool {
        self.of(id).is_some_and(MessagingAnswer::is_on)
    }

    /// Whether there is a yes for `id` that does not count.
    pub(super) fn is_doubted(&self, id: &AdapterId) -> bool {
        let given = self.state(id) == Some(ConsentState::Added);
        given && !self.is_on(id) && self.of(id).is_some_and(|a| !a.changing)
    }

    /// Why the user is to be asked about `id` again, if there is a yes that does not count.
    pub(super) fn again(&self, id: &AdapterId) -> Option<AskedAgain> {
        let why = self.doubts.get(id).copied();
        self.is_doubted(id)
            .then(|| why.unwrap_or(AskedAgain::Earlier))
    }

    /// The yes for `id` does not count any more ([`doubt`](Self::doubt)), because of `why`.
    pub(super) fn doubt_for(&mut self, id: &AdapterId, why: AskedAgain) {
        self.doubts.insert(id.clone(), why);
        self.doubt(id);
    }

    /// The yes for `id`, if there is one, does not count until the user gives it again, for the next servers too once it
    /// is saved. That something of it can be left is still known.
    pub(super) fn doubt(&mut self, id: &AdapterId) {
        for a in self.items.iter_mut().filter(|a| a.adapter == *id) {
            a.set_up = None;
        }
    }

    /// Whether anything of Witty's can be in the configuration of `id`'s agent.
    pub(super) fn may_have_left(&self, id: &AdapterId) -> bool {
        self.of(id)
            .is_some_and(|a| a.changing || a.state == Some(ConsentState::Added))
    }

    /// Whether messages for `id` can be on at the next start by what the store holds now.
    pub(super) fn may_be_stored_as_on(&self, id: &AdapterId) -> bool {
        !self.loaded || self.stored_on.contains(id)
    }

    /// The user was told what the answer about `id` leaves.
    pub(super) fn note_told(&mut self, id: &AdapterId) {
        for a in self.items.iter_mut().filter(|a| a.adapter == *id) {
            a.told = true;
        }
    }

    /// These permission rules for `id` are the user's own.
    pub(super) fn note_users_rules(&mut self, id: &AdapterId, rules: Vec<String>) {
        if let Some(a) = self.items.iter_mut().find(|a| a.adapter == *id) {
            a.users_rules = rules;
        }
    }

    /// `answer` is the user's now.
    pub(super) fn set(&mut self, answer: MessagingAnswer) {
        match self.items.iter_mut().find(|a| a.adapter == answer.adapter) {
            Some(item) => *item = answer,
            None => self.items.push(answer),
        }
    }

    /// Puts `before` back in the place of the answer about `id`. A yes among them does not count: the configuration was
    /// changed since.
    pub(super) fn put_back(&mut self, id: &AdapterId, before: Option<MessagingAnswer>) {
        self.items.retain(|a| a.adapter != *id);
        self.items.extend(before);
        self.doubt(id);
    }

    /// Nothing of Witty's is in the configuration of `id`'s agent any more. Only a "Never" is still an answer then.
    pub(super) fn all_gone(&mut self, id: &AdapterId) {
        self.items
            .retain(|a| a.adapter != *id || a.state == Some(ConsentState::Never));
        for a in self.items.iter_mut().filter(|a| a.adapter == *id) {
            a.changing = false;
            a.told = false;
        }
    }

    /// The kinds about which a yes came too late for the server before, which the next save forgets.
    pub(super) fn take_missed(&mut self) -> Vec<AdapterId> {
        std::mem::take(&mut self.missed)
    }

    /// When they are to be saved again, if they are not saved.
    pub(super) fn save_due(&self) -> Option<Instant> {
        self.again.map(|(when, _)| when)
    }

    /// Saves them; if that fails, it is due again after a pause that grows.
    pub(super) fn save(&mut self, now: Instant) -> Result<(), StoreError> {
        if !self.are_used() {
            return Ok(());
        }
        let saved = self.write(None);
        self.again = saved.is_err().then(|| {
            let pause = self.again.map_or(self.first_pause, |(_, pause)| {
                (pause * 2).min(self.first_pause * MAX_PAUSES)
            });
            (now + pause, pause)
        });
        saved
    }

    /// Saves them for the server that takes over from this process, `own`, and never again. The user said yes about the
    /// kinds `missed`, too late for this server.
    pub(super) fn leave(
        &mut self,
        own: Option<AgentProcess>,
        missed: Vec<AdapterId>,
    ) -> Result<(), StoreError> {
        self.missed.extend(missed);
        let saved = self.write(own);
        self.used = Use::Over;
        self.again = None;
        saved
    }

    fn write(&mut self, handed_over_by: Option<AgentProcess>) -> Result<(), StoreError> {
        if !self.loaded {
            self.load(true)?;
        }
        self.store.save(&MessagingAnswers {
            items: self.items.clone(),
            handed_over_by,
            missed: self.missed.clone(),
        })?;
        self.stored_on = on_by(&self.items);
        Ok(())
    }
}

/// The kinds that are on by `items`.
fn on_by(items: &[MessagingAnswer]) -> HashSet<AdapterId> {
    let on = items.iter().filter(|a| a.is_on());
    on.map(|a| a.adapter.clone()).collect()
}

#[cfg(test)]
mod tests {
    use witty_core::ServerEntry;

    use super::*;

    struct Nothing;

    impl MessagingStore for Nothing {
        fn load(&self) -> Result<MessagingAnswers, StoreError> {
            Ok(MessagingAnswers::default())
        }
        fn save(&self, _: &MessagingAnswers) -> Result<(), StoreError> {
            Ok(())
        }
    }

    /// Nobody knows what the change in between left of what the yes had set up.
    #[test]
    fn a_yes_that_is_put_back_does_not_count() {
        let id = AdapterId::new("codex").unwrap();
        let mut answers = Answers::new(Box::new(Nothing), SAVE_RETRY);
        let yes = MessagingAnswer {
            state: Some(ConsentState::Added),
            set_up: Some(ServerEntry {
                command: vec!["witty-server".to_owned()],
                runtime_dir: None,
            }),
            ..MessagingAnswer::new(id.clone())
        };
        answers.set(yes.clone());
        assert!(answers.is_on(&id) && !answers.is_doubted(&id));
        answers.put_back(&id, Some(yes));
        assert!(!answers.is_on(&id) && answers.is_doubted(&id));
        assert!(answers.may_have_left(&id));
    }
}
