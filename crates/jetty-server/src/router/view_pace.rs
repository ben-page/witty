//! How often a view caused by terminal output may be sent.
//!
//! Each key (a window, or the Overview) may send one view per interval. The first offer after a quiet interval
//! sends at once; offers inside the interval only mark the key pending, and the key's one view goes out when its
//! interval ends, so a burst of output costs one view per interval, never one per chunk. Any send, whatever caused
//! it, starts the key's interval and clears its pending mark. The rule reads no clock: time comes in as `now`.

use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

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
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the router uses it from the next task")
)]
pub(crate) struct ViewPace<K: Copy + Eq + Hash> {
    interval: Duration,
    slots: HashMap<K, Slot>,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the router uses it from the next task")
)]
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

    /// Moves every pending key into `out`, for a client that asked for the state at once. Their intervals are
    /// unchanged: the caller [`sent`](Self::sent)s each.
    pub(crate) fn take_all(&mut self, out: &mut Vec<K>) {
        for (key, slot) in &mut self.slots {
            if slot.pending {
                slot.pending = false;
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
