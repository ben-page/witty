//! Records that come a frame after their event. The event went on untagged; left pending, its record would tag a
//! later event, of the key's twin perhaps. So while the tap answers, an event with no record is remembered for one
//! frame, and a record that may be of it in that frame is spent on it.
//!
//! A frame's late records are the last of its records, in order. So a record is spent on the last remembered event
//! it may be of, or one before that for each later record of the drain that may be of it too
//! ([`KeyTagger::event_of`]): an event that never had a record (in the first frame after the window gets the keyboard
//! back, whose drain the app drops, or before the tap turned on) is passed over for the one whose record came late.
//! Not always: the count of later records takes in the next frame's own records too, so when those may be of the same
//! key, a late record can still fall on an event that never had one.
//!
//! Such an event can still take a record that is not its own, whose own event would then take the next one's, and
//! so on. Hence the limit of one frame, and one exception: the record of a press that came up in its own frame may
//! still tag a later press ([`KeyTagger::spend`]).
//!
//! A limit: while one twin is held, egui calls the other's press a repeat, and late, such a press looks like an
//! autorepeat, so it is not remembered. Its record may then be spent on another late press of that frame. The shortest
//! orders that leave a key down so are one twin held while the other goes down, both come up (in either order) and
//! either goes down again, in one frame, all four records late. One of them, with Keypad 5 held: the main 5 down,
//! Keypad 5 up, the main 5 up and Keypad 5 down. The main 5's record is spent on Keypad 5's second press, and Keypad
//! 5's own tags its next autorepeat as one more press. Its release ends that one, and the `5` its second press went as
//! stays down in the program until a 5 is pressed and released again.

use egui::Key;
use witty_platform::{KeyAction, KeyRecord, MAX_KEY_RECORDS};

use super::{KeyTagger, Pending, PressedKey, keypad_of, predicts};

/// The most events remembered; past it the oldest is forgotten, since the late records are the last ones' of a frame.
const UNTAGGED_CAP: usize = MAX_KEY_RECORDS;

/// The frame's presses and releases that found no record, in order.
#[derive(Debug)]
pub(super) struct Untagged(Vec<(KeyAction, PressedKey)>);

impl Default for Untagged {
    fn default() -> Self {
        Self(Vec::with_capacity(UNTAGGED_CAP))
    }
}

impl Untagged {
    fn push(&mut self, action: KeyAction, event: PressedKey) {
        if self.0.len() == UNTAGGED_CAP {
            self.0.remove(0);
        }
        self.0.push((action, event));
    }

    /// Forgets every event.
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// The releases that can be of `press`, with their index.
    fn releases_of(&self, press: PressedKey) -> impl Iterator<Item = (usize, &PressedKey)> {
        self.0
            .iter()
            .enumerate()
            .filter(move |(_, (action, e))| {
                *action == KeyAction::Release && press.releases_as(e.key, e.physical)
            })
            .map(|(i, (_, e))| (i, e))
    }

    /// The buffer's capacity, to show a frame allocates nothing.
    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.0.capacity()
    }
}

impl KeyTagger {
    /// Remembers a press that found no record, unless it is an autorepeat: egui calls it one, or a recorded key at its
    /// place is down (after one twin's release, egui calls the other's autorepeat a first press). A key whose own
    /// release found no record in this frame is up.
    pub(super) fn missed_press(&mut self, key: Key, physical: Option<Key>, repeat: bool) {
        let down = self
            .down
            .presses()
            .filter(|d| d.repeats_as(key, physical))
            .count();
        let event = PressedKey {
            key,
            physical,
            keypad: None,
        };
        if self.mods_now.is_some() && !repeat && down <= self.untagged.releases_of(event).count() {
            self.untagged.push(KeyAction::Press, event);
        }
    }

    /// Remembers a release that found no record.
    pub(super) fn missed_release(&mut self, key: Key, physical: Option<Key>) {
        if self.mods_now.is_some() {
            let event = PressedKey {
                key,
                physical,
                keypad: None,
            };
            self.untagged.push(KeyAction::Release, event);
        }
    }

    /// Spends the drain's record at `at`, new in this frame, on the event of the last frame it is of
    /// ([`Self::event_of`]); `false` when there is none.
    ///
    /// A press's key is down from now on. When its event's release came in that frame too, the record may as well be
    /// of a press still to come, so it stays pending: a press that no unspent record predicts takes it. A key still
    /// held is no such case, since its next press event is an autorepeat. A release's key is up.
    pub(super) fn spend(&mut self, at: usize) -> bool {
        let record = self.drained[at];
        let Some(found) = self.event_of(at) else {
            return false;
        };
        let (_, event) = self.untagged.0.remove(found);
        match record.action {
            KeyAction::Press => {
                let press = PressedKey {
                    keypad: keypad_of(record.key),
                    ..event
                };
                self.down.press(record.code, press);
                let released = self
                    .untagged
                    .releases_of(press)
                    .any(|(i, e)| i >= found && e.key == press.key);
                if released {
                    self.file(Pending {
                        spent: true,
                        ..Pending::new(record, self.frame)
                    });
                }
            }
            KeyAction::Release => {
                self.down.lose(record.code);
                self.pending.retain(|p| p.record.code != record.code);
            }
        }
        true
    }

    /// The remembered event the drain's record at `at` is of, if any: the last one it may be of, or as many before
    /// that as the drain's later records that may be of it too. A frame's late records are the last of its records,
    /// in order, so an event before them never had one (the window had just got the keyboard back).
    fn event_of(&self, at: usize) -> Option<usize> {
        let record = self.drained[at];
        let mut events = self
            .untagged
            .0
            .iter()
            .enumerate()
            .rev()
            .filter(|&(_, &event)| self.may_be_of(record, event))
            .map(|(i, _)| i);
        let last = events.next()?;
        let later = self.drained[at + 1..]
            .iter()
            .filter(|&&r| self.may_be_of(r, self.untagged.0[last]))
            .count();
        Some(events.take(later).last().unwrap_or(last))
    }

    /// Whether `record` may be of the remembered `event`: a release of a key that is down, of an event at its place;
    /// else of an event it predicts.
    fn may_be_of(&self, record: KeyRecord, (action, event): (KeyAction, PressedKey)) -> bool {
        action == record.action
            && match self.down.unreleased(record.code) {
                Some(press) if record.action == KeyAction::Release => {
                    press.releases_as(event.key, event.physical)
                }
                _ => predicts(record.key, event.key, event.physical),
            }
    }
}
