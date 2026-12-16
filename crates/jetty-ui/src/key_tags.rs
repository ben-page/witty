//! Matching the key tap's keypad records to egui's key presses (ADR-0033).
//!
//! egui reports a keypad key as its main-row twin (Keypad 4 is `Num4`, or `ArrowLeft` with Num Lock off) and drops
//! the Super, Hyper, Meta and lock modifiers. The key tap records each keypad press with every modifier. Each frame
//! [`KeyTagger::begin_frame`] files the tap's new press records as pending, and [`KeyTagger::tag`] gives a first
//! press of the key a record predicts that record's keypad name and modifiers. Records are matched, never trusted: a
//! record no press claims by the end of the frame after the one it was drained in is dropped, and a press no record
//! predicts goes on untagged.
//!
//! Keypad `*` has no egui key: egui reports it as `Text("*")` only.
//!
//! Modules: `text_only` is Keypad `*`'s half of the tagger; `fake_tap` is the tests' key tap.

#[cfg(test)]
mod fake_tap;
mod text_only;

use egui::{Event, Key};
use jetty_platform::{
    KeyAction, KeyMods, KeyRecord, KeyTap, KeypadKey, MAX_KEY_RECORDS, RecordedKey,
};

#[cfg(test)]
pub(crate) use fake_tap::FakeTap;
use text_only::{HELD_TEXT_CAP, HeldText};
pub(crate) use text_only::{TextKeypad, keypad_text};

/// The most records pending at once: a frame's drain and the one before it, each capped at [`MAX_KEY_RECORDS`] by
/// the tap's contract. A tap that breaks it loses its oldest records, never memory.
const PENDING_CAP: usize = 2 * MAX_KEY_RECORDS;

/// How many frames a record stays pending: the frame it was drained in and the next.
const FRAMES_PENDING: u64 = 2;

/// The keypad name and full modifiers a key press gets from its record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeypadTag {
    /// The keypad key the platform reported.
    pub key: KeypadKey,
    /// The modifiers the platform reported with it.
    pub mods: KeyMods,
}

/// A keypad record's key, key code and modifiers: the part of a [`KeyRecord`] the matching uses.
#[derive(Debug, Clone, Copy)]
struct KeypadRecord {
    key: KeypadKey,
    code: u32,
    mods: KeyMods,
}

/// A press record waiting for the egui press (or, for a text-only key, the text) it predicts.
#[derive(Debug, Clone, Copy)]
struct Pending {
    record: KeypadRecord,
    /// The frame it was drained in.
    frame: u64,
    /// A text-only key's release record came before its text: its release is due as soon as it matches.
    released: bool,
}

/// Matches the key tap's keypad records to egui's key presses. Pure: it sees the tap only through [`KeyTap`], and
/// egui only through the events it is handed. Its buffers are reserved once, so a frame allocates nothing.
#[derive(Debug)]
pub(crate) struct KeyTagger {
    /// Press records not yet matched, oldest first.
    pending: Vec<Pending>,
    /// The frame's drain, reused.
    drained: Vec<KeyRecord>,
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
            held_text: Vec::with_capacity(HELD_TEXT_CAP),
            releases: Vec::with_capacity(MAX_KEY_RECORDS),
            frame: 0,
            mods_now: None,
        }
    }
}

impl KeyTagger {
    /// Starts a frame: drops the records drained two frames ago and the releases the last frame did not take,
    /// files the tap's new press records as pending, pairs a text-only key's release record with its press, and
    /// keeps the tap's modifiers. Any other release record is ignored: egui reports those releases itself, and the
    /// key router names them after their press.
    pub(crate) fn begin_frame(&mut self, tap: &mut dyn KeyTap) {
        self.frame += 1;
        let frame = self.frame;
        self.pending.retain(|p| frame - p.frame < FRAMES_PENDING);
        self.releases.clear();
        self.drained.clear();
        tap.drain(&mut self.drained);
        for i in 0..self.drained.len() {
            let full = self.drained[i];
            // A main twin's record names no keypad key: it is not matched.
            let RecordedKey::Keypad(key) = full.key else {
                continue;
            };
            let record = KeypadRecord {
                key,
                code: full.code,
                mods: full.mods,
            };
            match full.action {
                KeyAction::Press => {
                    if self.pending.len() == PENDING_CAP {
                        self.pending.remove(0);
                    }
                    self.pending.push(Pending {
                        record,
                        frame,
                        released: false,
                    });
                }
                KeyAction::Release if keypad_text(record.key).is_some() => self.release(record),
                KeyAction::Release => {}
            }
        }
        self.mods_now = tap.mods_now();
    }

    /// The tag for `ev`: for a first press (not a repeat), the oldest pending record that predicts its key, which is
    /// consumed with every record before it that predicts a key (egui never reported those). A text-only record
    /// (Keypad `*`) is skipped, not dropped: it waits for its text ([`Self::tag_text`]) or ages out. Any other
    /// event gets `None` and consumes nothing.
    pub(crate) fn tag(&mut self, ev: &Event) -> Option<KeypadTag> {
        let Event::Key {
            key,
            pressed: true,
            repeat: false,
            ..
        } = ev
        else {
            return None;
        };
        let found = self
            .pending
            .iter()
            .position(|p| predicted_key(p.record.key) == Some(*key))?;
        let record = self.pending[found].record;
        let mut i = 0;
        self.pending.retain(|p| {
            let keep = i > found || (i < found && predicted_key(p.record.key).is_none());
            i += 1;
            keep
        });
        let tag = KeypadTag {
            key: record.key,
            mods: record.mods,
        };
        tracing::trace!(key = ?tag.key, mods = tag.mods.bits(), "a keypad record tags a press");
        Some(tag)
    }

    /// The tap's modifiers at the start of the frame, `None` while the platform cannot tell.
    pub(crate) fn mods_now(&self) -> Option<KeyMods> {
        self.mods_now
    }

    /// Drops every pending record, held text-only key and release due (the window lost the keyboard).
    pub(crate) fn forget(&mut self) {
        self.pending.clear();
        self.held_text.clear();
        self.releases.clear();
    }

    /// The pending records' keys, oldest first.
    #[cfg(test)]
    fn pending_keys(&self) -> impl Iterator<Item = KeypadKey> + '_ {
        self.pending.iter().map(|p| p.record.key)
    }

    /// The buffers' capacities, to show a frame allocates nothing.
    #[cfg(test)]
    fn capacities(&self) -> [usize; 4] {
        [
            self.pending.capacity(),
            self.drained.capacity(),
            self.held_text.capacity(),
            self.releases.capacity(),
        ]
    }
}

/// The egui key a press of `k` arrives as (egui-winit 0.38 over winit 0.30), or `None` for Keypad `*`, which egui
/// reports as text only. Every eframe upgrade re-checks this table (ADR-0033); a wrong row costs that key its
/// keypad name, never a wrong key.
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
