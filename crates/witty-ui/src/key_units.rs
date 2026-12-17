//! A frame's keyboard input as units (pure, tested in `input_router`): a key
//! press with the `Text` it typed, a `Text` with no press behind it, or any
//! other event. The window pairs a frame's events once, before the mode
//! chain; every consumer takes or passes a whole unit.

use egui::Event;

use crate::input::may_type_text;
use crate::key_tags::{KeyTag, KeyTagger, TextKeypad, keypad_types_text};

/// One unit of a frame's keyboard input, as the mode chain sees it: a key press (or repeat) with the `Text` it
/// typed, a `Text` with no press behind it (an input method's commit, a Compose result, Keypad `*`), or any other
/// event. A consumer takes or passes the whole unit: a press a mode takes takes its text too, so no consumer drops
/// "the text of the key it took" on its own. Made by [`pair_keys`]; read through [`UnitAt::unit`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct KeyUnit<'a> {
    /// The press, the bare `Text`, or the other event.
    pub event: &'a Event,
    /// The press's text: the `Text` right after it in its frame. `None` for a press that got none (a dead key,
    /// a Ctrl chord), and for any other unit.
    pub text: Option<&'a str>,
    /// The key tagger's tag for a press or release of a keypad key or its main twin (ADR-0033).
    pub tag: Option<KeyTag>,
    /// What a bare `Text` is when a keypad key egui reports as text only typed it (Keypad `*`).
    pub text_keypad: Option<TextKeypad>,
}

#[cfg(test)]
impl<'a> KeyUnit<'a> {
    /// `event` alone: no text, no tag.
    pub(crate) const fn lone(event: &'a Event) -> Self {
        Self {
            event,
            text: None,
            tag: None,
            text_keypad: None,
        }
    }
}

impl KeyUnit<'_> {
    /// How many of the frame's events the unit holds: two for a press with its text, else one.
    #[must_use]
    pub(crate) fn events(&self) -> usize {
        1 + usize::from(self.text.is_some())
    }

    /// Whether it is a key's autorepeat, for what one press does once. egui's flag alone is wrong while a main key and
    /// its keypad twin are held: the second one's press, which has a tag, comes as a repeat, and after one's release
    /// the other's autorepeat comes as a first press.
    #[must_use]
    pub(crate) fn is_repeat(&self, tagger: &KeyTagger) -> bool {
        let Event::Key {
            key,
            physical_key,
            pressed: true,
            repeat,
            ..
        } = self.event
        else {
            return false;
        };
        self.tag.is_none() && (*repeat || tagger.holds(*key, *physical_key))
    }
}

/// Where a unit sits in its frame's events, and its tags. Kept by index, so the buffer of units
/// outlives the frame's events and is reused.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct UnitAt {
    /// The index of its event.
    at: usize,
    /// The event after it is its press's text.
    typed: bool,
    tag: Option<KeyTag>,
    text_keypad: Option<TextKeypad>,
}

impl UnitAt {
    /// The unit in `events`, which must be the frame [`pair_keys`] read (see [`covers`]). `None` only when
    /// `events` is too short for it or has no `Text` where its press's text was: other events may still give a
    /// wrong unit.
    #[must_use]
    pub(crate) fn unit<'a>(&self, events: &'a [Event]) -> Option<KeyUnit<'a>> {
        let event = events.get(self.at)?;
        let text = if self.typed {
            match events.get(self.at + 1)? {
                Event::Text(t) => Some(t.as_str()),
                _ => return None,
            }
        } else {
            None
        };
        Some(KeyUnit {
            event,
            text,
            tag: self.tag,
            text_keypad: self.text_keypad,
        })
    }
}

/// Turns a frame's events into units, in order, into `units` (cleared first, its allocation kept). A key press
/// or repeat of a key that types text takes the `Text` right after it: egui-winit sends a key's text in the same
/// frame, right after its press. Anything between them (a release, an input method event, another press) means
/// the text is not the press's, so it is a unit of its own, as is a `Text` in a later frame than its press
/// (it is typed). A key that types nothing (an arrow, Keypad Begin) takes no text: a `Text` after
/// it is bare, as Keypad `*`'s is. `tags[i]` is `events[i]`'s tag (missing: none). Pure.
pub(crate) fn pair_keys(events: &[Event], tags: &[Option<KeyTag>], units: &mut Vec<UnitAt>) {
    units.clear();
    let mut at = 0;
    while at < events.len() {
        let tag = tags.get(at).copied().flatten();
        let typed = match &events[at] {
            Event::Key {
                key, pressed: true, ..
            } => {
                matches!(events.get(at + 1), Some(Event::Text(_)))
                    && tag
                        .and_then(KeyTag::keypad)
                        .map_or_else(|| may_type_text(*key), keypad_types_text)
            }
            _ => false,
        };
        units.push(UnitAt {
            at,
            typed,
            tag,
            text_keypad: None,
        });
        at += if typed { 2 } else { 1 };
    }
}

/// Whether `units` tile `events`: each starts where the one before ended, and the last ends at the frame's last
/// event. A `debug_assert` that the units were paired from this frame; another frame of the same shape passes.
#[must_use]
pub(crate) fn covers(units: &[UnitAt], events: &[Event]) -> bool {
    let mut next = 0;
    for u in units {
        if u.at != next {
            return false;
        }
        next = u.at + 1 + usize::from(u.typed);
    }
    next == events.len()
}

/// Gives each bare `Text` unit its keypad key, when `tagger` matches it to Keypad `*` ([`KeyTagger::tag_text`]),
/// before any consumer sees it: the record is used up with the unit, whoever takes it.
pub(crate) fn tag_bare_texts(events: &[Event], units: &mut [UnitAt], tagger: &mut KeyTagger) {
    for u in units {
        if let Some(Event::Text(text)) = events.get(u.at)
            && !u.typed
            && !text.is_empty()
        {
            u.text_keypad = tagger.tag_text(text);
        }
    }
}
