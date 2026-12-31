//! The user's answers about messages between agents, and saving them until it works: a "No" that is lost would be a "Yes"
//! after a restart.

use std::time::{Duration, Instant};

use witty_core::{AdapterId, ConsentState, MessagingAnswer, MessagingStore, StoreError};

/// The first pause before answers that could not be saved are saved again, by default. Each later one is twice as long.
pub(super) const SAVE_RETRY: Duration = Duration::from_secs(5);
/// The longest such pause, as a multiple of the first: an hour or so.
const MAX_PAUSES: u32 = 512;

/// The user's answers, as they are stored or will be.
pub(super) struct Answers {
    store: Box<dyn MessagingStore>,
    items: Vec<MessagingAnswer>,
    /// Whether the store was read. Until it was, what it holds must not be written over.
    loaded: bool,
    /// When to save again what could not be saved, and the pause before that.
    again: Option<(Instant, Duration)>,
    first_pause: Duration,
}

impl Answers {
    pub(super) fn new(store: Box<dyn MessagingStore>, first_pause: Duration) -> Self {
        let mut answers = Self {
            store,
            items: Vec::new(),
            loaded: false,
            again: None,
            first_pause,
        };
        if let Err(e) = answers.load() {
            tracing::warn!(error = %e, "the answers about agent messages are not loaded; they stay off");
        }
        answers
    }

    /// Reads the store. An answer given since stands.
    fn load(&mut self) -> Result<(), StoreError> {
        let stored = self.store.load()?;
        self.loaded = true;
        for item in stored {
            if self.of(&item.adapter).is_none() {
                self.items.push(item);
            }
        }
        Ok(())
    }

    pub(super) fn of(&self, id: &AdapterId) -> Option<&MessagingAnswer> {
        self.items.iter().find(|a| a.adapter == *id)
    }

    pub(super) fn state(&self, id: &AdapterId) -> Option<ConsentState> {
        self.of(id).map(|a| a.state)
    }

    pub(super) fn set(&mut self, answer: MessagingAnswer) {
        match self.items.iter_mut().find(|a| a.adapter == answer.adapter) {
            Some(item) => *item = answer,
            None => self.items.push(answer),
        }
    }

    /// Puts `before` back in the place of the answer about `id`.
    pub(super) fn put_back(&mut self, id: &AdapterId, before: Option<MessagingAnswer>) {
        self.items.retain(|a| a.adapter != *id);
        self.items.extend(before);
    }

    /// When they are to be saved again, if they are not saved.
    pub(super) fn save_due(&self) -> Option<Instant> {
        self.again.map(|(when, _)| when)
    }

    /// Saves them; if that fails, it is due again after a pause that grows.
    pub(super) fn save(&mut self, now: Instant) -> Result<(), StoreError> {
        let read = if self.loaded { Ok(()) } else { self.load() };
        let saved = read.and_then(|()| self.store.save(&self.items));
        self.again = saved.is_err().then(|| {
            let pause = self.again.map_or(self.first_pause, |(_, pause)| {
                (pause * 2).min(self.first_pause * MAX_PAUSES)
            });
            (now + pause, pause)
        });
        saved
    }
}
