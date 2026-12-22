//! Deciding where keyboard and mouse input goes (pure, tested): shortcuts
//! versus key events for the terminal, and the resize-mode keys. The pointer's
//! rules (wheel, clicks, cell mapping) are in `pointer`.

use egui::{Event, Key, Modifiers};
use witty_config::{Action, Chord};
use witty_core::FocusDir;
use witty_platform::{KeyMods, KeypadKey};
use witty_protocol::{KeyCode, KeyEvent, KeyKind, MAX_KEY_TEXT, WireText};

use crate::input::{egui_mod_bits, key_event, keypad_name, may_type_text, platform_mod_bits};
use crate::key_tags::{KeyTag, KeyTagger, PressedKey, TextKeypad, keypad_types_text};
use crate::key_units::KeyUnit;

/// What one input event turned into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Routed {
    /// A shortcut fired.
    Action(Action),
    /// A profile's shortcut fired: open a tab with the profile at this index.
    Profile(usize),
    /// A key event for the focused terminal.
    Key(KeyEvent),
    /// Text with no key behind it (a compose or input-method result) for the
    /// focused terminal.
    Text(String),
    /// Clipboard text arrived (only ever requested by the paste action).
    Paste(String),
}

/// A key press (or repeat) as the router reads it.
#[derive(Clone, Copy, Debug)]
struct Press {
    key: Key,
    physical: Option<Key>,
    mods: Modifiers,
    kind: KeyKind,
    /// The keypad key it goes as, when the key tap says egui's `key` is a keypad key (ADR-0033).
    keypad: Option<KeypadKey>,
    /// The modifier bits only the key tap knows (Super, Hyper, Meta, the locks), added to egui's.
    platform: u8,
    /// The platform's code of the key, when the press was tagged.
    code: Option<u32>,
    /// The press in [`KeyRouter::held`] this is a repeat of.
    repeats: Option<usize>,
}

/// A press sent and still held physically.
#[derive(Clone, Debug)]
struct HeldPress {
    /// Taken when a preview ends the press early. Keep its identity until
    /// key-up so autorepeat and its text cannot type in the next preview.
    event: Option<KeyEvent>,
    /// The press as egui reported it, and the keypad key it went as: its repeats go as that key too.
    pressed: PressedKey,
    /// The platform's code of the key: what tells it from its twin. `None` for a press without a tag.
    code: Option<u32>,
}

impl HeldPress {
    /// Whether it has a code, and the tagger says that key is down.
    fn is_down(&self, tagger: &KeyTagger) -> bool {
        self.code.is_some_and(|c| tagger.is_down(c))
    }
}

/// Turns units of egui input ([`KeyUnit`]) into shortcuts and key events.
///
/// A press and its text arrive as one unit, and the router sends one key event for it. It also owns the rules
/// the server cannot know: a key used by a shortcut never reaches the terminal (its text goes with its unit, and
/// its release is dropped); a press of a text key without Ctrl or Alt that got no text (a dead key, a Compose
/// step) is dropped, since the engine would type the key's own character for it; and only the releases of
/// presses it sent are sent.
///
/// A main key and its keypad twin look the same in egui, so egui's repeat flag and a release alone do not say which
/// of two held twins they are about. The key tagger's tags do:
///
/// - A press with a tag is a press, whatever egui's flag says.
/// - A press without a tag that egui calls a first press is a repeat when a key at its place is down by the tagger's
///   account: after one twin's release, egui calls the other's autorepeat a first press.
/// - Any other press follows egui's flag. A repeat goes as the newest press held at its place.
/// - A release with a tag releases the press with its code, else one at its place that had no tag, else nothing: it
///   is then the release of a press the router did not send (a shortcut's). One without a tag releases the newest
///   press at its place, one egui calls by the same key first (the 4 and Keypad 4's arrow have one place).
/// - A press whose key the tagger says is no longer down, its release lost or taken for its twin's, is released with
///   the next release at its place. So no key stays down in the program as long as each key's records come in their
///   event's frame or the next, but in one order (`key_tags::late`): one twin held while the other goes down, both
///   come up and either goes down again, in one frame, all four records a frame late. Without its release record
///   the tagger counts the key as down. When one twin's release record is lost, its release ends the other's press,
///   and its own press stays down until a later release at its place that has no tag (or the key's next press and
///   release).
///
/// A key event's modifiers are egui's Shift, Alt and Ctrl with the key tagger's Super, Hyper, Meta, Caps Lock
/// and Num Lock: a tagged press's record's, else the frame's (ADR-0033). Keypad `*`, which egui reports as text
/// only, goes as its keypad key when its unit was tagged ([`crate::key_units::tag_bare_texts`]).
///
/// Call order for each unit: [`owed_release`](Self::owed_release), [`route`](Self::route); after the frame's
/// last unit, [`finish_frame`](Self::finish_frame).
#[derive(Debug, Default)]
pub struct KeyRouter {
    /// The presses sent and still held, in press order: at most one
    /// for each key code, and one without a code for each key egui can tell
    /// from the others.
    held: Vec<HeldPress>,
    /// The text-only keypad keys (Keypad `*`) pressed and not yet released.
    held_text: Vec<KeypadKey>,
    /// The frame's text-only releases from the tagger, reused.
    releases: Vec<KeypadKey>,
}

impl KeyRouter {
    /// Sends the release of a press this router sent. A release of any other
    /// press (a shortcut's, or one from before [`forget`](Self::forget)) is
    /// not sent.
    pub(crate) fn owed_release(
        &mut self,
        unit: &KeyUnit<'_>,
        tagger: &KeyTagger,
        out: &mut Vec<Routed>,
    ) {
        let Event::Key {
            key,
            physical_key,
            pressed: false,
            modifiers,
            ..
        } = unit.event
        else {
            return;
        };
        let platform = unit.tag.map_or(tagger.mods_now(), |t| Some(t.mods));
        let mods = egui_mod_bits(*modifiers) | platform_mod_bits(platform);
        let at_place = |h: &HeldPress| h.pressed.is_at(*key, *physical_key);
        let same_key = |h: &HeldPress| h.pressed.key == *key && at_place(h);
        let newest = |of: &dyn Fn(&HeldPress) -> bool| {
            let find =
                |at: &dyn Fn(&HeldPress) -> bool| self.held.iter().rposition(|h| at(h) && of(h));
            find(&same_key).or_else(|| find(&at_place))
        };
        let found = match unit.tag {
            Some(tag) => self
                .held
                .iter()
                .position(|h| h.code == Some(tag.code) && h.is_down(tagger))
                .or_else(|| newest(&|h| h.code.is_none())),
            None => newest(&|_| true),
        };
        let released = found.and_then(|i| self.held.remove(i).event);
        if let Some(press) = &released {
            out.push(Routed::Key(release_of(press, mods)));
        }
        self.held.retain(|h| {
            let stale = h.code.is_some() && !h.is_down(tagger) && at_place(h);
            // The same key's, pressed again since: one release is enough.
            if stale
                && let Some(event) = &h.event
                && released.as_ref().is_none_or(|r| r.key != event.key)
            {
                out.push(Routed::Key(release_of(event, mods)));
            }
            !stale
        });
    }

    /// Routes one unit. A press tagged as a keypad key goes as that key
    /// (shortcuts still match egui's key); a tagged bare text as Keypad `*`.
    /// `tagger` gives the platform's modifiers and the keys that are down, and
    /// matches the text a press did not type to Keypad `*`. `bindings` are the configured shortcuts;
    /// `profile_bindings` are the profiles' shortcuts (chord, profile
    /// index), checked after `bindings`.
    pub(crate) fn route(
        &mut self,
        unit: &KeyUnit<'_>,
        tagger: &mut KeyTagger,
        bindings: &[(Chord, Action)],
        profile_bindings: &[(Chord, usize)],
        out: &mut Vec<Routed>,
    ) {
        match unit.event {
            Event::Key {
                key,
                physical_key,
                pressed: true,
                repeat,
                modifiers,
            } => {
                let physical = *physical_key;
                let repeats = match unit.tag {
                    Some(_) => None,
                    None => self.repeated(*key, physical, *repeat, tagger),
                };
                if repeats.is_some_and(|i| self.held[i].event.is_none()) {
                    return;
                }
                let kind = if unit.tag.is_none() && (*repeat || repeats.is_some()) {
                    KeyKind::Repeat
                } else {
                    KeyKind::Press
                };
                let keypad = match repeats {
                    // A repeat goes as the press it repeats went, with the frame's modifiers.
                    Some(i) => self.held[i].pressed.keypad,
                    None => unit.tag.and_then(KeyTag::keypad),
                };
                let platform = unit.tag.map_or(tagger.mods_now(), |t| Some(t.mods));
                let untyped = self.route_press(
                    Press {
                        key: *key,
                        physical,
                        mods: *modifiers,
                        kind,
                        keypad,
                        platform: platform_mod_bits(platform),
                        code: unit.tag.map(|t| t.code),
                        repeats,
                    },
                    unit.text,
                    bindings,
                    profile_bindings,
                    out,
                );
                // The text of a press of a key that types none (a repeat of
                // Keypad Begin, which pairs as egui's Num5) is not the press's:
                // it goes as a bare text.
                if let Some(text) = untyped {
                    let keypad = tagger.tag_text(text);
                    self.route_text(text, keypad, tagger, out);
                }
            }
            Event::Text(text) => self.route_text(text, unit.text_keypad, tagger, out),
            Event::Paste(text) => out.push(Routed::Paste(text.clone())),
            // Releases are `owed_release`'s. Copy/Cut only arrive when egui's
            // clipboard shortcuts are on; the app turns them off so Ctrl+C and
            // Ctrl+X reach the shell as keys.
            _ => {}
        }
    }

    /// The held press that a press event without a tag repeats, by its
    /// index: the newest at its place; when egui does not call it a repeat,
    /// the newest there whose key is down by the tagger's account.
    fn repeated(
        &self,
        key: Key,
        physical: Option<Key>,
        repeat: bool,
        tagger: &KeyTagger,
    ) -> Option<usize> {
        self.held
            .iter()
            .rposition(|h| h.pressed.repeats_as(key, physical) && (repeat || h.is_down(tagger)))
    }

    /// Ends the frame: sends the release of each Keypad `*` press it sent
    /// whose release record `tagger` drained this frame, with the frame's
    /// modifiers.
    pub(crate) fn finish_frame(&mut self, tagger: &mut KeyTagger, out: &mut Vec<Routed>) {
        tagger.take_releases(&mut self.releases);
        let mods = tagger.mods_now();
        for i in 0..self.releases.len() {
            let key = self.releases[i];
            self.send_text_release(key, mods, out);
        }
        self.releases.clear();
    }

    /// Sends a text-only keypad key's release, with the frame's modifiers
    /// (`mods`), if this router sent its press.
    fn send_text_release(&mut self, key: KeypadKey, mods: Option<KeyMods>, out: &mut Vec<Routed>) {
        let Some(i) = self.held_text.iter().position(|&k| k == key) else {
            return;
        };
        self.held_text.swap_remove(i);
        let mut release = KeyEvent::new(KeyCode::Named(keypad_name(key)), KeyKind::Release);
        // egui reports no event for the key, so every modifier is the tap's.
        release.mods = mods.map_or(0, KeyMods::bits);
        out.push(Routed::Key(release));
    }

    /// Whether a text-only key is still held by this router.
    pub(crate) fn holds_text(&self, key: KeypadKey) -> bool {
        self.held_text.contains(&key)
    }

    /// Releases every press still held, preserving each key's wire identity.
    /// The window supplies the current modifiers when it sends the releases.
    pub(crate) fn release_all(&mut self) -> Vec<KeyEvent> {
        self.held
            .iter_mut()
            .filter_map(|h| h.event.take().map(|event| release_of(&event, 0)))
            .chain(
                self.held_text
                    .drain(..)
                    .map(|k| KeyEvent::new(KeyCode::Named(keypad_name(k)), KeyKind::Release)),
            )
            .collect()
    }

    /// Forgets the presses sent and not released, so their releases are not
    /// sent (for a change of the keyboard's terminal: a release owed to one terminal must not reach
    /// another).
    pub fn forget(&mut self) {
        self.held.clear();
        self.held_text.clear();
    }

    /// A press and its text (empty: none). A shortcut takes both. A text key
    /// without Ctrl sends its text with it (too long for a key event: the
    /// text alone, so it types once); with no text it types nothing, unless
    /// Alt is held (the engine's chord). Any other press goes without text:
    /// a Ctrl chord types nothing, even where the platform sends text; the
    /// text of a key that types none (by the press it repeats) is returned,
    /// untyped. A keypad navigation key that Num Lock turned into a digit
    /// while held only types: the program gets no more of the navigation key.
    fn route_press<'t>(
        &mut self,
        press: Press,
        text: Option<&'t str>,
        bindings: &[(Chord, Action)],
        profile_bindings: &[(Chord, usize)],
        out: &mut Vec<Routed>,
    ) -> Option<&'t str> {
        let text = text.filter(|t| !t.is_empty());
        if let Some(shortcut) = shortcut(press, bindings, profile_bindings) {
            out.push(shortcut);
        } else if press.mods.ctrl {
            self.send_press(press, "", out);
        } else if types_text(press) {
            match text {
                Some(text) if text.len() <= MAX_KEY_TEXT => self.send_press(press, text, out),
                Some(text) => out.push(Routed::Text(text.to_owned())),
                None if press.mods.alt => self.send_press(press, "", out),
                None => {}
            }
        } else {
            if !renamed_by_num_lock(press) {
                self.send_press(press, "", out);
            }
            return text;
        }
        None
    }

    /// Bare text: Keypad `*` when its unit was tagged, else text.
    fn route_text(
        &mut self,
        text: &str,
        keypad: Option<TextKeypad>,
        tagger: &KeyTagger,
        out: &mut Vec<Routed>,
    ) {
        if text.is_empty() {
            return;
        }
        match keypad {
            Some(keypad) => {
                if keypad.release_first {
                    self.send_text_release(keypad.key, tagger.mods_now(), out);
                }
                self.send_text_keypad(keypad, text, out);
            }
            None => out.push(Routed::Text(text.to_owned())),
        }
    }

    /// Sends a text-only keypad key's press or repeat, typing `text`, and
    /// owes its release.
    fn send_text_keypad(&mut self, keypad: TextKeypad, text: &str, out: &mut Vec<Routed>) {
        // Too long for a key event (a keypad key types one character): the text alone, as for a press.
        let Ok(text) = WireText::try_new(text) else {
            out.push(Routed::Text(text.to_owned()));
            return;
        };
        let mut event = KeyEvent::new(KeyCode::Named(keypad_name(keypad.key)), keypad.kind);
        // egui reports no modifiers with a `Text`, so every modifier is the tap's.
        event.mods = keypad.mods.bits();
        event.text = text;
        if !self.held_text.contains(&keypad.key) {
            self.held_text.push(keypad.key);
        }
        out.push(Routed::Key(event));
    }

    /// Sends the press as a key event (its keypad key's, when it has one)
    /// and owes its release.
    fn send_press(&mut self, press: Press, text: &str, out: &mut Vec<Routed>) {
        debug_assert!(
            text.len() <= MAX_KEY_TEXT,
            "route_press sends longer text as Text"
        );
        let Some(mut event) = key_event(press.key, press.physical, press.mods, press.kind, text)
        else {
            return;
        };
        event.mods |= press.platform;
        if let Some(k) = press.keypad {
            event.key = KeyCode::Named(keypad_name(k));
            // Both describe a character key.
            event.shifted = None;
            event.base_layout = None;
        }
        match press.repeats.map(|i| &self.held[i]) {
            Some(held) if held.code.is_some() => {
                // The same key whatever a modifier makes of it now: its release names its press.
                if let Some(previous) = &held.event {
                    event.key = previous.key;
                }
            }
            _ => self.hold(press, &event),
        }
        out.push(Routed::Key(event));
    }

    /// Suppress autorepeat after a hint completed. The physical release
    /// removes this entry as for a preview that already sent its release.
    pub(crate) fn hold_hint(&mut self, unit: &KeyUnit<'_>) {
        let Event::Key {
            key,
            physical_key,
            pressed: true,
            repeat: false,
            ..
        } = unit.event
        else {
            return;
        };
        let pressed = PressedKey {
            key: *key,
            physical: *physical_key,
            keypad: unit.tag.and_then(KeyTag::keypad),
        };
        let code = unit.tag.map(|t| t.code);
        if self
            .held
            .iter()
            .any(|h| h.code == code && (code.is_some() || h.pressed.is_at(*key, *physical_key)))
        {
            return;
        }
        self.held.push(HeldPress {
            event: None,
            pressed,
            code,
        });
    }

    /// Owes `press`, sent as `event`, its release. It replaces the press
    /// with its code, or without one the same key's that has none.
    fn hold(&mut self, press: Press, event: &KeyEvent) {
        let pressed = PressedKey {
            key: press.key,
            physical: press.physical,
            keypad: press.keypad,
        };
        self.held.retain(|h| {
            let same_key = h.pressed.place() == pressed.place()
                && h.pressed.repeats_as(press.key, press.physical);
            h.code != press.code || (h.code.is_none() && !same_key)
        });
        self.held.push(HeldPress {
            event: Some(event.clone()),
            pressed,
            code: press.code,
        });
    }
}

/// The release of the sent `press`, with the modifier bits `mods`.
fn release_of(press: &KeyEvent, mods: u8) -> KeyEvent {
    let mut release = KeyEvent::new(press.key, KeyKind::Release);
    release.mods = mods;
    release.base_layout = press.base_layout;
    release
}

/// Whether the press repeats a keypad navigation key that now types: Num Lock went on while it was held. (Keypad
/// Begin is egui's `Num5` either way.)
fn renamed_by_num_lock(press: Press) -> bool {
    press.kind == KeyKind::Repeat
        && press
            .keypad
            .is_some_and(|k| k != KeypadKey::Begin && !keypad_types_text(k))
        && may_type_text(press.key)
}

/// Whether a `Text` event follows the press: a keypad key's says (Keypad Begin, egui's `Num5`, types none), else egui's
/// key's.
fn types_text(press: Press) -> bool {
    press
        .keypad
        .map_or_else(|| may_type_text(press.key), keypad_types_text)
}

/// The shortcut a key press fires, if any: an action, else a profile.
fn shortcut(
    press: Press,
    bindings: &[(Chord, Action)],
    profile_bindings: &[(Chord, usize)],
) -> Option<Routed> {
    // Keypad Begin types nothing and is no digit, though egui names it `Num5`.
    if press.keypad == Some(KeypadKey::Begin) {
        return None;
    }
    let (key, keymods) = (press.key, press.mods);
    if let Some(action) = crate::shortcuts::match_action(bindings, key, press.physical, keymods) {
        return Some(Routed::Action(action));
    }
    if let Some(i) = crate::shortcuts::match_binding(profile_bindings, key, press.physical, keymods)
    {
        return Some(Routed::Profile(i));
    }
    if key == Key::Insert && keymods.shift && !keymods.ctrl && !keymods.alt {
        return Some(Routed::Action(Action::Paste));
    }
    None
}

/// What a key press means in resize mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeKey {
    /// Move the focused pane's edge this way by this many cells.
    Nudge(FocusDir, u16),
    /// Leave resize mode.
    Finish,
    /// Anything else: leave resize mode and handle the key normally.
    Other,
}

/// Cells an arrow moves an edge; with Shift, [`BIG_STEP`].
const STEP: u16 = 1;
const BIG_STEP: u16 = 5;

/// Classifies a key press in resize mode: an arrow nudges (Shift: 5 cells),
/// Enter or Escape finishes.
#[must_use]
pub fn resize_key(key: Key, mods: Modifiers) -> ResizeKey {
    let dir = match key {
        Key::ArrowLeft => FocusDir::Left,
        Key::ArrowRight => FocusDir::Right,
        Key::ArrowUp => FocusDir::Up,
        Key::ArrowDown => FocusDir::Down,
        Key::Enter | Key::Escape => return ResizeKey::Finish,
        _ => return ResizeKey::Other,
    };
    if mods.ctrl || mods.alt || mods.command {
        return ResizeKey::Other;
    }
    ResizeKey::Nudge(dir, if mods.shift { BIG_STEP } else { STEP })
}

#[cfg(test)]
mod tests;
