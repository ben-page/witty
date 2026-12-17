//! The queue of [`KeyRecord`]s a tap holds between `drain` calls.

use std::collections::VecDeque;

use super::{KeyRecord, MAX_KEY_RECORDS};

/// The records not yet drained, oldest first; at most [`MAX_KEY_RECORDS`], and a push onto a full queue drops the
/// oldest. It reserves its whole capacity once, so pushing and draining never allocate.
#[derive(Debug)]
pub(crate) struct RecordQueue {
    queue: VecDeque<KeyRecord>,
}

impl Default for RecordQueue {
    fn default() -> Self {
        Self {
            queue: VecDeque::with_capacity(MAX_KEY_RECORDS),
        }
    }
}

impl RecordQueue {
    /// Queues `record`, dropping the oldest when [`MAX_KEY_RECORDS`] are queued.
    pub(crate) fn push(&mut self, record: KeyRecord) {
        if self.queue.len() == MAX_KEY_RECORDS {
            self.queue.pop_front();
        }
        self.queue.push_back(record);
    }

    /// Appends every queued record to `out`, oldest first, and empties the queue. `out` grows only if the caller's
    /// buffer is too small.
    pub(crate) fn drain_into(&mut self, out: &mut Vec<KeyRecord>) {
        out.extend(self.queue.drain(..));
    }

    /// Drops every queued record.
    #[cfg(any(test, feature = "x11"))]
    pub(crate) fn clear(&mut self) {
        self.queue.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{KeyAction, KeyMods, KeypadKey, RecordedKey};

    fn record(code: u32) -> KeyRecord {
        KeyRecord {
            key: RecordedKey::Keypad(KeypadKey::Kp1),
            action: KeyAction::Press,
            code,
            mods: KeyMods::EMPTY,
        }
    }

    #[test]
    fn a_full_queue_drops_the_oldest() {
        let mut queue = RecordQueue::default();
        let total = u32::try_from(MAX_KEY_RECORDS).expect("the cap fits") + 1;
        for code in 0..total {
            queue.push(record(code));
        }
        let mut out = Vec::new();
        queue.drain_into(&mut out);
        let codes: Vec<u32> = out.iter().map(|r| r.code).collect();
        assert_eq!(codes, (1..total).collect::<Vec<_>>());
    }

    #[test]
    fn drain_appends_and_empties_and_clear_drops() {
        let mut queue = RecordQueue::default();
        queue.push(record(1));
        queue.push(record(2));
        let mut out = vec![record(9)];
        queue.drain_into(&mut out);
        assert_eq!(out.len(), 3, "appended after what `out` held");
        queue.drain_into(&mut out);
        assert_eq!(out.len(), 3, "emptied");
        queue.push(record(3));
        queue.clear();
        queue.drain_into(&mut out);
        assert_eq!(out.len(), 3, "cleared");
    }

    #[test]
    fn pushing_and_draining_never_allocate() {
        let mut queue = RecordQueue::default();
        let capacity = queue.queue.capacity();
        let mut out = Vec::with_capacity(MAX_KEY_RECORDS);
        for round in 0..3 {
            for code in 0..=u32::try_from(MAX_KEY_RECORDS).expect("the cap fits") {
                queue.push(record(code + round));
            }
            out.clear();
            queue.drain_into(&mut out);
        }
        assert_eq!(queue.queue.capacity(), capacity);
    }
}
