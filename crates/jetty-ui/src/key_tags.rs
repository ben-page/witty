//! Matching the key tap's records to egui's key events (ADR-0033).
//!
//! egui reports a keypad key as its main-row twin (Keypad 4 is `Num4`, or `ArrowLeft` with Num Lock off) and drops
//! the Super, Hyper, Meta and lock modifiers. The key tap records each press and release of a keypad key, and of the
//! main key that is its twin, with every modifier and the key's code. Each frame [`KeyTagger::begin_frame`] files
//! the tap's new records as pending, and [`KeyTagger::tag`] gives a press or a release of the key a record predicts
//! that record's name, code and modifiers: so two twins held together are told apart by their codes. Records are
//! matched, never trusted: a record no event claims by the end of the frame after the one it was drained in is
//! dropped, and an event no record predicts goes on untagged (its record may come a frame late: see `late`).
//!
//! egui's own repeat flag cannot tell twins apart (it calls the second twin's press a repeat, and the first
//! autorepeat after one twin's release a press), so a press takes its record whatever the flag says: a tap records
//! no autorepeat. A limit: when a held key's autorepeat and its twin's press come in one frame, the autorepeat may
//! take the twin's record. Each still types once, and every later repeat and release is right.
//!
//! The rules, in order:
//!
//! 1. A record that predicts an event of the last frame that found none is late: it is spent on that event (`late`).
//! 2. A press takes the oldest press record that predicts it, an unspent one first, but not a held key's next press
//!    record while that key's release is still to come. The older press records are dropped, and its key is down.
//! 3. A release takes the oldest release record of a key that is down with its physical key and its key; else of a
//!    press that was never matched and predicts it; else of a key that is down with its physical key. Its key is up
//!    from the next frame on.
//! 4. A record no event took by the end of the next frame is dropped. A release's key is then up.
//!
//! Keypad `*` has no egui key: egui reports it as `Text("*")` only.
//!
//! Modules: `down` is the list of recorded keys that are down; `late` spends a record that comes a frame late on its
//! own event; `text_only` is Keypad `*`'s half of the tagger; `fake_tap` is the tests' key tap.

mod down;
#[cfg(test)]
mod fake_tap;
mod late;
mod text_only;

use egui::{Event, Key};
use jetty_platform::{
    KeyAction, KeyMods, KeyRecord, KeyTap, KeypadKey, MAX_KEY_RECORDS, RecordedKey,
};

use crate::input::may_type_text;
use down::DownKeys;
pub(crate) use down::PressedKey;
#[cfg(test)]
pub(crate) use fake_tap::FakeTap;
use late::Untagged;
use text_only::{HELD_TEXT_CAP, HeldText};
pub(crate) use text_only::{TextKeypad, keypad_text};

/// The most records pending at once: a frame's drain and the one before it, each capped at [`MAX_KEY_RECORDS`] by
/// the tap's contract. A tap that breaks it loses its oldest records, never memory.
const PENDING_CAP: usize = 2 * MAX_KEY_RECORDS;

/// How many frames a record stays pending: the frame it was drained in and the next.
const FRAMES_PENDING: u64 = 2;

/// What a press or a release gets from its record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeyTag {
    /// The key the platform reported.
    pub key: RecordedKey,
    /// The platform's code of the key, which pairs the release with its press.
    pub code: u32,
    /// The modifiers the platform reported with it.
    pub mods: KeyMods,
}

impl KeyTag {
    /// The keypad key; `None` for a main twin, whose name and text are egui's.
    pub(crate) fn keypad(self) -> Option<KeypadKey> {
        keypad_of(self.key)
    }
}

/// A record waiting for the egui event (or, for a text-only key, the text) it predicts.
#[derive(Debug, Clone, Copy)]
struct Pending {
    record: KeyRecord,
    /// The frame it was drained in.
    frame: u64,
    /// A text-only key's release record came before its text: its release is due as soon as it matches.
    released: bool,
    /// A press record spent on an event of the frame before ([`KeyTagger::spend`]): only a press no other record
    /// predicts takes it.
    spent: bool,
}

impl Pending {
    fn new(record: KeyRecord, frame: u64) -> Self {
        Self {
            record,
            frame,
            released: false,
            spent: false,
        }
    }

    fn is(&self, action: KeyAction) -> bool {
        self.record.action == action
    }
}

/// Matches the key tap's records to egui's key events. Pure: it sees the tap only through [`KeyTap`], and egui only
/// through the events it is handed. Its buffers are reserved once, so a frame allocates nothing.
#[derive(Debug)]
pub(crate) struct KeyTagger {
    /// Records not yet matched, oldest first (a text-only key's release is never among them).
    pending: Vec<Pending>,
    /// The frame's drain, reused.
    drained: Vec<KeyRecord>,
    /// The recorded keys that are down.
    down: DownKeys,
    /// The last frame's events that found no record, until this frame's records are drained; then this frame's.
    untagged: Untagged,
    /// Text-only keys held, oldest first.
    held_text: Vec<HeldText>,
    /// Text-only keys released in this frame, for [`KeyTagger::take_releases`].
    releases: Vec<KeypadKey>,
    /// The current frame's number.
    frame: u64,
    /// The tap's modifiers at the start of the frame.
    mods_now: Option<KeyMods>,
}

impl Default for KeyTagger {
    fn default() -> Self {
        Self {
            pending: Vec::with_capacity(PENDING_CAP),
            drained: Vec::with_capacity(MAX_KEY_RECORDS),
            down: DownKeys::default(),
            untagged: Untagged::default(),
            held_text: Vec::with_capacity(HELD_TEXT_CAP),
            releases: Vec::with_capacity(MAX_KEY_RECORDS),
            frame: 0,
            mods_now: None,
        }
    }
}

impl KeyTagger {
    /// Starts a frame: drops the records drained two frames ago (a release among them still takes its key off the
    /// down list) and the text-only releases the last frame did not take, files the tap's new records as pending but
    /// those of the last frame's events ([`Self::spend`]), pairs a text-only key's release record with its press, and
    /// keeps the tap's modifiers.
    pub(crate) fn begin_frame(&mut self, tap: &mut dyn KeyTap) {
        self.frame += 1;
        self.down.begin_frame();
        while self
            .pending
            .first()
            .is_some_and(|p| self.frame - p.frame >= FRAMES_PENDING)
        {
            self.drop_oldest();
        }
        self.releases.clear();
        self.drained.clear();
        tap.drain(&mut self.drained);
        for i in 0..self.drained.len() {
            let record = self.drained[i];
            if record.action == KeyAction::Release && text_of(record.key).is_some() {
                self.release_text(record);
            } else if !self.spend(record) {
                self.file(Pending::new(record, self.frame));
            }
        }
        self.untagged.clear();
        self.mods_now = tap.mods_now();
    }

    /// Files `record` as the newest pending one.
    fn file(&mut self, record: Pending) {
        if self.pending.len() == PENDING_CAP {
            self.drop_oldest();
        }
        self.pending.push(record);
    }

    /// Drops the oldest pending record, which no event claimed. A release says its key is up all the same.
    fn drop_oldest(&mut self) {
        let p = self.pending.remove(0);
        if p.is(KeyAction::Release) {
            self.down.lose(p.record.code);
        }
    }

    /// The tag for `ev`, a key's press or release: the oldest pending record of that action that predicts it, which
    /// is consumed. Any other event, and one no record predicts, gets `None` and consumes nothing.
    ///
    /// A press takes its record whatever its `repeat` flag, and drops every older press record that predicts a key
    /// (egui never reported those). A text-only record (Keypad `*`) is skipped, not dropped: it waits for its text
    /// ([`Self::tag_text`]) or ages out. Which record a release takes is at
    /// [`Self::take_release`].
    pub(crate) fn tag(&mut self, ev: &Event) -> Option<KeyTag> {
        let Event::Key {
            key,
            physical_key,
            pressed,
            repeat,
            ..
        } = ev
        else {
            return None;
        };
        let taken = if *pressed {
            self.take_press(*key, *physical_key)
        } else {
            self.take_release(*key, *physical_key)
        };
        let Some(record) = taken else {
            if *pressed {
                self.missed_press(*key, *physical_key, *repeat);
            } else {
                self.missed_release(*key, *physical_key);
            }
            return None;
        };
        let tag = KeyTag {
            key: record.key,
            code: record.code,
            mods: record.mods,
        };
        // A main twin can be a digit of a password: only a keypad key is logged.
        if let Some(key) = tag.keypad() {
            tracing::trace!(
                ?key,
                mods = tag.mods.bits(),
                "a keypad record tags an event"
            );
        }
        Some(tag)
    }

    /// Takes the record of a press of `key`, and remembers the key as down. The record of a held key's next press is
    /// not yet its turn while that key's release is still to come: this press is an autorepeat before both.
    fn take_press(&mut self, key: Key, physical: Option<Key>) -> Option<KeyRecord> {
        let release_to_come = |i: usize| {
            let code = self.pending[i].record.code;
            self.down.unreleased(code).is_some()
                && self.pending[..i]
                    .iter()
                    .any(|p| p.is(KeyAction::Release) && p.record.code == code)
        };
        let find = |spent: bool| {
            self.pending.iter().enumerate().position(|(i, p)| {
                p.spent == spent
                    && p.is(KeyAction::Press)
                    && predicts(p.record.key, key, physical)
                    && !release_to_come(i)
            })
        };
        let found = find(false).or_else(|| find(true))?;
        let record = self.take(found);
        self.down.press(
            record.code,
            PressedKey {
                key,
                physical,
                keypad: keypad_of(record.key),
            },
        );
        Some(record)
    }

    /// Takes the record of a release of `key`: that of a key that is down, went down at its place and has egui's key
    /// (the 4 and Keypad 4's arrow have one place); else that of a press that was never matched; else that of a key
    /// down at its place under another of egui's keys (Num Lock or Shift changed since). A key that is down goes before
    /// a press never matched, whose events egui may never have reported.
    fn take_release(&mut self, key: Key, physical: Option<Key>) -> Option<KeyRecord> {
        let find = |of: &dyn Fn(RecordedKey, Option<PressedKey>) -> bool| {
            self.pending.iter().position(|p| {
                p.is(KeyAction::Release) && of(p.record.key, self.down.unreleased(p.record.code))
            })
        };
        let at_place = |d: PressedKey| d.releases_as(key, physical);
        let found = find(&|_, down| down.is_some_and(|d| d.key == key && at_place(d)))
            .or_else(|| find(&|recorded, down| down.is_none() && predicts(recorded, key, physical)))
            .or_else(|| find(&|_, down| down.is_some_and(at_place)))?;
        let record = self.take(found);
        self.down.release(record.code);
        Some(record)
    }

    /// Takes the pending record at `found`, and drops the older ones it shows will never be claimed: those of its
    /// own key, and for a press every other press but a text-only key's.
    fn take(&mut self, found: usize) -> KeyRecord {
        let record = self.pending[found].record;
        let mut i = 0;
        self.pending.retain(|p| {
            let older = i < found;
            let passed = p.record.code == record.code
                || (record.action == KeyAction::Press
                    && p.is(KeyAction::Press)
                    && text_of(p.record.key).is_none());
            let keep = i > found || (older && !passed);
            i += 1;
            keep
        });
        record
    }

    /// Whether the recorded key with `code` is down: a press matched, and its release neither matched before this
    /// frame nor given up on. It stays true to the end of the frame its release matched in, since a frame's events
    /// are all tagged before any is routed, and those before the release are still the held key's.
    pub(crate) fn is_down(&self, code: u32) -> bool {
        self.down.is_down(code)
    }

    /// Whether a press event of `key` and `physical` that has no tag can be the autorepeat of a recorded key that is
    /// down ([`Self::is_down`]).
    pub(crate) fn holds(&self, key: Key, physical: Option<Key>) -> bool {
        self.down.holds(key, physical)
    }

    /// The tap's modifiers at the start of the frame, `None` while the platform cannot tell.
    pub(crate) fn mods_now(&self) -> Option<KeyMods> {
        self.mods_now
    }

    /// Drops every pending record, every key that is down, event without a record, held text-only key and release due
    /// (the window lost the keyboard).
    pub(crate) fn forget(&mut self) {
        self.pending.clear();
        self.down.clear();
        self.untagged.clear();
        self.held_text.clear();
        self.releases.clear();
    }

    /// The pending records' keys, oldest first.
    #[cfg(test)]
    fn pending_keys(&self) -> impl Iterator<Item = RecordedKey> + '_ {
        self.pending.iter().map(|p| p.record.key)
    }

    /// The buffers' capacities, to show a frame allocates nothing.
    #[cfg(test)]
    fn capacities(&self) -> [usize; 6] {
        [
            self.pending.capacity(),
            self.drained.capacity(),
            self.down.capacity(),
            self.untagged.capacity(),
            self.held_text.capacity(),
            self.releases.capacity(),
        ]
    }
}

/// The keypad key `key` names; `None` for a main twin.
fn keypad_of(key: RecordedKey) -> Option<KeypadKey> {
    match key {
        RecordedKey::Keypad(k) => Some(k),
        RecordedKey::MainTwin(_) => None,
    }
}

/// The text egui reports for `key` in place of a key event, if it does ([`keypad_text`]).
fn text_of(key: RecordedKey) -> Option<&'static str> {
    keypad_of(key).and_then(keypad_text)
}

/// Whether an event of egui's `key` and `physical` is what the recorded key `recorded` arrives as.
///
/// A keypad key is known by egui's key; but egui gives the arrows, Home, Delete and the rest of their cluster
/// physical keys the keypad does not share, so an event from there is no keypad key's. A main twin is known by its
/// place, since a layout may type anything there (a French one `(` on the 5); but an arrow from the 4's place is
/// Keypad 4's, with Num Lock off.
fn predicts(recorded: RecordedKey, key: Key, physical: Option<Key>) -> bool {
    match recorded {
        RecordedKey::Keypad(k) => {
            let from_cluster = physical == Some(key) && key != Key::Enter && !may_type_text(key);
            predicted_key(k) == Some(key) && !from_cluster
        }
        RecordedKey::MainTwin(k) => physical.is_some_and(|place| {
            predicted_key(k) == Some(place) && may_type_text(place) == may_type_text(key)
        }),
    }
}

/// The egui key a press of `k` arrives as (egui-winit 0.38 over winit 0.30), or `None` for Keypad `*`, which egui
/// reports as text only. Every eframe upgrade re-checks this table (ADR-0033); a wrong row costs that key its
/// keypad name, never a wrong key. It is also the physical key of the main key that is `k`'s twin.
pub(crate) fn predicted_key(k: KeypadKey) -> Option<Key> {
    use KeypadKey as K;
    Some(match k {
        K::Kp0 => Key::Num0,
        K::Kp1 => Key::Num1,
        K::Kp2 => Key::Num2,
        K::Kp3 => Key::Num3,
        K::Kp4 => Key::Num4,
        // Begin has no logical key in winit: egui falls back to the physical key, Keypad 5.
        K::Kp5 | K::Begin => Key::Num5,
        K::Kp6 => Key::Num6,
        K::Kp7 => Key::Num7,
        K::Kp8 => Key::Num8,
        K::Kp9 => Key::Num9,
        K::Decimal => Key::Period,
        K::Divide => Key::Slash,
        K::Subtract => Key::Minus,
        K::Add => Key::Plus,
        K::Enter => Key::Enter,
        K::Equal => Key::Equals,
        K::Separator => Key::Comma,
        K::Left => Key::ArrowLeft,
        K::Right => Key::ArrowRight,
        K::Up => Key::ArrowUp,
        K::Down => Key::ArrowDown,
        K::PageUp => Key::PageUp,
        K::PageDown => Key::PageDown,
        K::Home => Key::Home,
        K::End => Key::End,
        K::Insert => Key::Insert,
        K::Delete => Key::Delete,
        K::Multiply => return None,
    })
}

/// Whether a press of `k` is followed by a `Text` event (egui-winit 0.38 over winit 0.30), so the key router waits
/// for it. The rule: a key whose keysym types a printable character does; a key with no character (Begin, the
/// navigation keys) or a control character egui drops (Keypad Enter's carriage return, as for the main Enter) does
/// not, and goes at once. Re-checked with [`predicted_key`] on every eframe upgrade (ADR-0033); a wrong `true` drops
/// the key's press, a wrong `false` sends it without its text.
pub(crate) fn keypad_types_text(k: KeypadKey) -> bool {
    use KeypadKey as K;
    match k {
        K::Kp0
        | K::Kp1
        | K::Kp2
        | K::Kp3
        | K::Kp4
        | K::Kp5
        | K::Kp6
        | K::Kp7
        | K::Kp8
        | K::Kp9
        | K::Decimal
        | K::Divide
        | K::Multiply
        | K::Subtract
        | K::Add
        | K::Equal
        | K::Separator => true,
        K::Enter
        | K::Begin
        | K::Left
        | K::Right
        | K::Up
        | K::Down
        | K::PageUp
        | K::PageDown
        | K::Home
        | K::End
        | K::Insert
        | K::Delete => false,
    }
}

#[cfg(test)]
mod tests;
