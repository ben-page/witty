//! How often a view caused by terminal output may be sent.
//!
//! Each key (a window, or the Overview) may send one view per interval. The first offer after a quiet interval sends at
//! once; offers inside the interval only mark the key pending, and the key's one view goes out when its interval ends,
//! so a burst of output costs one view per interval, never one per chunk. A send reported through `sent` starts the
//! key's interval and clears its pending mark; the router reports an immediate send only for a pending key, so a send
//! with nothing waiting does not delay the next output's send. Every key the rule hands out (`due`, `take_due`,
//! `take_all`) counts as sent when handed out. The rule reads no clock: time comes in as `now`. What caused a view
//! ([`ViewCause`]) decides whether it is offered to the rule at all.

use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

/// What caused a change a window's view may show, which decides whether that view is paced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ViewCause {
    /// A terminal's output: the view is paced.
    Output,
    /// Anything else: the view goes at once.
    Immediate,
}

/// What to do with an offered view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Offer {
    /// Send the view now; the offer started the key's interval.
    SendNow,
    /// Hold the view: the key is pending until its interval ends.
    Pending,
}

/// One key's pacing state.
#[derive(Clone, Copy, Debug)]
struct Slot {
    /// When the key's last view was sent.
    last_send: Instant,
    /// A view was offered since `last_send` and not yet sent.
    pending: bool,
}

/// Paces the views of the keys offered to it.
#[derive(Debug)]
pub(crate) struct ViewPace<K: Copy + Eq + Hash> {
    interval: Duration,
    slots: HashMap<K, Slot>,
}

impl<K: Copy + Eq + Hash> ViewPace<K> {
    /// A rule that lets each key send one view per `interval`.
    pub(crate) fn new(interval: Duration) -> Self {
        Self {
            interval,
            slots: HashMap::new(),
        }
    }

    /// A view for `key` is wanted at `now`: send it now if the key's interval has ended, else mark it pending.
    pub(crate) fn offer(&mut self, key: K, now: Instant) -> Offer {
        match self.slots.get_mut(&key) {
            Some(slot) if now < slot.last_send + self.interval => {
                slot.pending = true;
                Offer::Pending
            }
            _ => {
                self.sent(key, now);
                Offer::SendNow
            }
        }
    }

    /// A view for `key` was sent at `now`, whatever caused it: its pending mark clears and its interval starts.
    pub(crate) fn sent(&mut self, key: K, now: Instant) {
        self.slots.insert(
            key,
            Slot {
                last_send: now,
                pending: false,
            },
        );
    }

    /// Whether `key` has a view waiting for its interval to end.
    pub(crate) fn is_pending(&self, key: K) -> bool {
        self.slots.get(&key).is_some_and(|slot| slot.pending)
    }

    /// When the router must wake: the earliest pending key's interval end.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.slots
            .values()
            .filter(|slot| slot.pending)
            .map(|slot| slot.last_send + self.interval)
            .min()
    }

    /// Moves every pending key whose interval ended at or before `now` into `out`. Each is then sent, so its
    /// interval starts at `now`.
    pub(crate) fn due(&mut self, now: Instant, out: &mut Vec<K>) {
        let interval = self.interval;
        for (key, slot) in &mut self.slots {
            if slot.pending && slot.last_send + interval <= now {
                slot.pending = false;
                slot.last_send = now;
                out.push(*key);
            }
        }
    }

    /// Whether `key`'s pending view is due at `now` (its interval ended); if so, it is taken: its pending mark clears
    /// and its interval starts at `now`, as [`due`](Self::due) does for every key.
    pub(crate) fn take_due(&mut self, key: K, now: Instant) -> bool {
        let interval = self.interval;
        match self.slots.get_mut(&key) {
            Some(slot) if slot.pending && slot.last_send + interval <= now => {
                slot.pending = false;
                slot.last_send = now;
                true
            }
            _ => false,
        }
    }

    /// Moves every pending key into `out`, for a client that asked for the state at once: each is sent now, so its
    /// interval starts at `now`, whatever was left of the last one.
    pub(crate) fn take_all(&mut self, now: Instant, out: &mut Vec<K>) {
        for (key, slot) in &mut self.slots {
            if slot.pending {
                slot.pending = false;
                slot.last_send = now;
                out.push(*key);
            }
        }
    }

    /// `key` left (its window closed): drop its state.
    pub(crate) fn forget(&mut self, key: K) {
        self.slots.remove(&key);
    }
}

#[cfg(test)]
mod tests;
