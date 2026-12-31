//! The user's answers about messages between agents, and saving them until it works: a "No" that is lost would be a "Yes"
//! after a restart.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use witty_core::messaging::AgentProcess;
use witty_core::{
    AdapterId, ConsentState, MessagingAnswer, MessagingAnswers, MessagingStore, StoreError,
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
    /// Whether the store was read. Until it was, what it holds must not be written over.
    loaded: bool,
    /// The stored yeses that do not count: the user has to give them again.
    doubted: HashSet<AdapterId>,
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
            loaded: false,
            doubted: HashSet::new(),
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
        for item in stored.items {
            if self.of(&item.adapter).is_none() {
                if late {
                    self.doubt(&item.adapter);
                }
                self.items.push(item);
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
        self.of(id).is_some_and(MessagingAnswer::is_on) && !self.doubted.contains(id)
    }

    /// Whether there is a yes for `id` that does not count.
    pub(super) fn is_doubted(&self, id: &AdapterId) -> bool {
        self.of(id).is_some_and(MessagingAnswer::is_on) && self.doubted.contains(id)
    }

    /// The stored yes for `id` does not count.
    pub(super) fn doubt(&mut self, id: &AdapterId) {
        self.doubted.insert(id.clone());
    }

    /// Whether anything of Witty's can be in the configuration of `id`'s agent.
    pub(super) fn may_have_left(&self, id: &AdapterId) -> bool {
        self.of(id)
            .is_some_and(|a| a.changing || a.state == Some(ConsentState::Added))
    }

    /// `answer` is the user's now.
    pub(super) fn set(&mut self, answer: MessagingAnswer) {
        self.doubted.remove(&answer.adapter);
        self.put(answer);
    }

    fn put(&mut self, answer: MessagingAnswer) {
        match self.items.iter_mut().find(|a| a.adapter == answer.adapter) {
            Some(item) => *item = answer,
            None => self.items.push(answer),
        }
    }

    /// Puts `before` back in the place of the answer about `id`. A yes among them does not count: the configuration was
    /// changed since.
    pub(super) fn put_back(&mut self, id: &AdapterId, before: Option<MessagingAnswer>) {
        self.items.retain(|a| a.adapter != *id);
        let Some(mut before) = before else {
            return;
        };
        if before.state == Some(ConsentState::Added) {
            before.set_up = None;
            self.doubt(id);
        }
        self.put(before);
    }

    /// Nothing of Witty's is in the configuration of `id`'s agent any more. Only a "Never" is still an answer then.
    pub(super) fn all_gone(&mut self, id: &AdapterId) {
        self.items
            .retain(|a| a.adapter != *id || a.state == Some(ConsentState::Never));
        for a in self.items.iter_mut().filter(|a| a.adapter == *id) {
            a.changing = false;
        }
        self.doubted.remove(id);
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

    /// Saves them for the server that takes over from this process, `own`, and never again.
    pub(super) fn leave(&mut self, own: Option<AgentProcess>) -> Result<(), StoreError> {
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
        })
    }
}
