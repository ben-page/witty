//! Keypad `*`, the keypad key egui has no key for: it reports it as `Text("*")` only.
//!
//! [`KeyTagger::tag_text`] matches its record to a bare `Text` (one no key press took), makes the same text a repeat
//! while the key is held, and [`KeyTagger::take_releases`] hands out its release record (paired with its press by
//! code).

use jetty_platform::{KeyMods, KeyRecord, KeypadKey};
use jetty_protocol::KeyKind;

use super::{KeyTagger, keypad_of, text_of};

/// The most text-only keys held at once (one Keypad `*` on each of a few keyboards). A tap that sends more
/// presses than releases loses its oldest, never memory.
pub(super) const HELD_TEXT_CAP: usize = 4;

/// What a `Text` the key router would send as bare text is, when a keypad key egui reports as text only (Keypad
/// `*`) typed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextKeypad {
    /// The keypad key.
    pub key: KeypadKey,
    /// A press, or a repeat while the key is held.
    pub kind: KeyKind,
    /// Every modifier, from the tap: egui reports none with a `Text`.
    pub mods: KeyMods,
    /// A press whose key's earlier release is due: that release goes before this press (a fast second tap, its
    /// release and press drained together), not at the end of the frame.
    pub release_first: bool,
}

/// A text-only key whose press matched its text and whose release record has not been drained.
#[derive(Debug, Clone, Copy)]
pub(super) struct HeldText {
    key: KeypadKey,
    code: u32,
}

impl KeyTagger {
    /// Pairs a text-only key's release record with its press, by code: a held key's release is due now; a press
    /// still waiting for its text is marked released. A release whose press aged out pairs with nothing.
    pub(super) fn release_text(&mut self, record: KeyRecord) {
        if let Some(i) = self.held_text.iter().position(|h| h.code == record.code) {
            let held = self.held_text.remove(i);
            self.releases.push(held.key);
        } else if let Some(p) = self.pending.iter_mut().find(|p| {
            p.record.code == record.code && !p.released && text_of(p.record.key).is_some()
        }) {
            p.released = true;
        }
    }

    /// What `text` is when it is a bare text unit (no key press behind it, see
    /// [`crate::key_units::pair_keys`]): a press of the oldest pending text-only record that types it, which is
    /// consumed; else, while such a key is held (its press matched, its release record not drained before this
    /// frame), a repeat; else `None`, and it stays text. A press takes the key's release still due in this frame,
    /// drained before it, as `release_first`.
    ///
    /// The app asks once for each bare text unit, before any mode sees it, so a `*` a mode takes (the search bar, a
    /// preedit, menu mode, the Overview's list search) still uses up its record. Only Keypad `*` itself, a Compose
    /// result or synthetic input make a bare text; a main-row press is never tagged, since Shift+8's text pairs
    /// with its press.
    pub(crate) fn tag_text(&mut self, text: &str) -> Option<TextKeypad> {
        let types = |k: KeypadKey| keypad_text(k) == Some(text);
        let matched = self.pending.iter().enumerate().find_map(|(i, p)| {
            let key = keypad_of(p.record.key).filter(|&k| types(k))?;
            Some((i, key))
        });
        if let Some((i, key)) = matched {
            let p = self.pending.remove(i);
            // A release due for the key now was drained before this press: the key went up before it went down.
            let release_first = match self.releases.iter().position(|&k| k == key) {
                Some(r) => {
                    self.releases.remove(r);
                    true
                }
                None => false,
            };
            if p.released {
                self.releases.push(key);
            } else {
                if self.held_text.len() == HELD_TEXT_CAP {
                    self.held_text.remove(0);
                }
                self.held_text.push(HeldText {
                    key,
                    code: p.record.code,
                });
            }
            tracing::trace!(
                ?key,
                mods = p.record.mods.bits(),
                "a keypad record tags a text"
            );
            return Some(TextKeypad {
                key,
                kind: KeyKind::Press,
                mods: p.record.mods,
                release_first,
            });
        }
        // A key released in this frame was still down for the frame's events: they came before its record.
        let key = self
            .held_text
            .iter()
            .map(|h| h.key)
            .chain(self.releases.iter().copied())
            .find(|&k| types(k))?;
        Some(TextKeypad {
            key,
            kind: KeyKind::Repeat,
            mods: self.mods_now.unwrap_or_default(),
            release_first: false,
        })
    }

    /// Appends the text-only keys released in this frame to `out`, each once. The key router calls it at the end
    /// of the frame and sends a release only for a press it sent. A frame that does not call it drops them.
    pub(crate) fn take_releases(&mut self, out: &mut Vec<KeypadKey>) {
        out.append(&mut self.releases);
    }
}

/// The text egui reports for a keypad key it has no `Key` for (Keypad `*`), or `None` for a key
/// [`predicted_key`](super::predicted_key) names. Re-checked with that table on every eframe upgrade (ADR-0033).
pub(crate) fn keypad_text(k: KeypadKey) -> Option<&'static str> {
    (k == KeypadKey::Multiply).then_some("*")
}
