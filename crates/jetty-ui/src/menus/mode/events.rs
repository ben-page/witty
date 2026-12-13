//! Menu mode's raw events: the lone Alt tap, the menu chords (Ctrl or Alt
//! plus a top menu's letter), a Ctrl or Alt key that leaves, and the
//! pointer and focus events that enter or leave the mode.

use egui::{Event, Key, Modifiers, Pos2};
use jetty_config::{Action, Chord, ChordModifier, MenuSettings};

use super::{MenuKey, MenuNav, key_char, menu_key};
use crate::key_units::KeyUnit;
use crate::menus::tree::{Entry, TopMenu};

/// Detects a lone Alt tap: Alt pressed then released with no other key,
/// pointer button or wheel event between, no Ctrl, Shift or Command held at
/// any point, and with the Alt modifier seen at some point (`AltGr` sends
/// the right Alt key code without it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AltTap {
    /// Alt is down and nothing else has happened since.
    armed: bool,
    /// The Alt modifier was reported while armed.
    alt_seen: bool,
}

impl AltTap {
    /// Feeds one event; `true` when it completes a lone tap (the release).
    ///
    /// The Alt key's own events are told by `key` (egui-winit falls back to
    /// the physical key, `AltLeft`/`AltRight`); whether their `modifiers`
    /// already show Alt depends on the platform's event order, so any Alt
    /// modifier seen from press to release counts.
    pub fn feed(&mut self, ev: &Event) -> bool {
        match ev {
            Event::Key {
                key: Key::AltLeft | Key::AltRight,
                pressed,
                repeat,
                modifiers,
                ..
            } => {
                if *pressed {
                    if !*repeat {
                        *self = Self {
                            armed: !other_modifier(*modifiers),
                            alt_seen: modifiers.alt,
                        };
                    }
                    false
                } else {
                    let tap = self.armed
                        && (self.alt_seen || modifiers.alt)
                        && !other_modifier(*modifiers);
                    self.reset();
                    tap
                }
            }
            Event::ModifiersChanged(m) => {
                if other_modifier(*m) {
                    self.reset();
                } else {
                    self.alt_seen |= self.armed && m.alt;
                }
                false
            }
            Event::Key { .. }
            | Event::Text(_)
            | Event::Ime(_)
            | Event::Paste(_)
            | Event::Copy
            | Event::Cut
            | Event::PointerButton { .. }
            | Event::MouseWheel { .. }
            | Event::WindowFocused(_) => {
                self.reset();
                false
            }
            _ => false,
        }
    }

    /// Forgets a press in progress (focus lost: the release may never come,
    /// as with Alt+Tab).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Ctrl, Shift or Command held: Alt with it is part of a chord, not a tap.
fn other_modifier(m: Modifiers) -> bool {
    m.ctrl || m.shift || m.command || m.mac_cmd
}

/// Which chord modifiers open menus (`[menus] chord_modifiers`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChordKeys {
    /// Ctrl plus a top menu's letter opens it.
    pub ctrl: bool,
    /// Alt plus a top menu's letter opens it.
    pub alt: bool,
}

impl ChordKeys {
    /// No menu chords.
    pub const NONE: Self = Self {
        ctrl: false,
        alt: false,
    };

    /// The chord modifiers `menus` configures.
    #[must_use]
    pub fn of(menus: &MenuSettings) -> Self {
        Self {
            ctrl: menus.has_chord_modifier(ChordModifier::Ctrl),
            alt: menus.has_chord_modifier(ChordModifier::Alt),
        }
    }
}

/// A menu chord opens the top menu at `Some(index)`: Ctrl alone with
/// `chords.ctrl`, or Alt alone with `chords.alt`, plus the logical key of a
/// top menu's letter. Ctrl+Alt (`AltGr` on Windows), Shift and the Mac
/// Command key make it no menu chord. (egui sets `command` with Ctrl off the
/// Mac; it is ignored.)
#[must_use]
pub fn menu_chord(tops: &[TopMenu], chords: ChordKeys, key: Key, mods: Modifiers) -> Option<usize> {
    let configured = if mods.ctrl {
        chords.ctrl
    } else {
        mods.alt && chords.alt
    };
    if !configured || (mods.ctrl && mods.alt) || mods.shift || mods.mac_cmd {
        return None;
    }
    let c = key_char(key)?;
    tops.iter().position(|t| t.letter == c)
}

/// Whether `key` with `mods` is one of the `kept` chords (Ctrl matched
/// with egui's `command` as egui matches shortcuts).
#[must_use]
pub(crate) fn is_kept(kept: &[(Key, Modifiers)], key: Key, mods: Modifiers) -> bool {
    kept.iter().any(|&(k, m)| k == key && mods.matches_exact(m))
}

/// What [`menu_event`] needs besides the event.
pub struct MenuInput<'a> {
    /// The bar's menus, in order.
    pub tops: &'a [TopMenu],
    /// The entries of the level a path opens (see [`menu_key`]).
    pub open_entries: &'a dyn Fn(&[usize]) -> Vec<Entry>,
    /// The shortcuts, to find the `menu_mode` chord.
    pub bindings: &'a [(Chord, Action)],
    /// A lone Alt tap enters menu mode (`[menus] alt_tap`).
    pub alt_tap: bool,
    /// The chord modifiers that open menus ([`ChordKeys::NONE`] while the
    /// window's chords are off: Jetty mode off, a preedit showing, or a
    /// dialog, the search bar or select mode open).
    pub chords: ChordKeys,
    /// The chords the surface under the menus keeps for itself (Ctrl+F in
    /// the Overview's list and search box): with menu mode off they open no
    /// menu.
    pub kept: &'a [(Key, Modifiers)],
    /// Whether a point is inside an open menu (a click elsewhere leaves).
    pub inside_menu: &'a dyn Fn(Pos2) -> bool,
}

/// One unit of input (a key press with its text), seen before anything else
/// routes it. `None`: not menu mode's, route it as usual. `Some`: menu mode
/// used it (while the mode is on, every key but a Ctrl or Alt one, which
/// leaves the mode and goes on, and `Text`; and the ones that enter it), a
/// press's text with it.
///
/// Enters on a lone Alt tap (with `alt_tap`), or opens a menu on a menu
/// chord ([`menu_chord`], unless the surface keeps it); the `menu_mode`
/// chord enters through the normal shortcut path. Leaves on the `menu_mode`
/// chord or an Alt tap while on, on focus loss, and on a pointer press
/// outside the open menus. While on, a press with Ctrl or Alt held (other
/// than the `menu_mode` chord and the modifier keys themselves) leaves
/// and is `None`: it goes on to the shortcuts and the terminal, and never
/// opens a menu. Repeats come first: a held chord keeps its menu.
pub(crate) fn menu_event(
    nav: &mut MenuNav,
    input: &MenuInput<'_>,
    unit: &KeyUnit<'_>,
) -> Option<MenuKey> {
    let ev = unit.event;
    let tap = nav.tap.feed(ev);
    match ev {
        Event::WindowFocused(false) => {
            nav.leave();
            return None;
        }
        Event::PointerButton {
            pos, pressed: true, ..
        } if nav.is_on() && !(input.inside_menu)(*pos) => {
            nav.leave();
            return None;
        }
        _ => {}
    }
    if tap {
        if nav.is_on() {
            nav.leave();
            return Some(MenuKey::Left);
        }
        if input.alt_tap {
            nav.enter();
            return Some(MenuKey::Consumed);
        }
        return None;
    }
    if !nav.is_on() {
        return off_event(nav, input, ev);
    }
    match ev {
        Event::Key {
            key,
            physical_key,
            pressed: true,
            repeat,
            modifiers,
        } => {
            let leader =
                crate::shortcuts::match_action(input.bindings, *key, *physical_key, *modifiers)
                    == Some(Action::MenuMode);
            // A held key repeats: only the arrows act on repeats, so holding
            // the letter that opened a menu never picks its entry.
            let arrow = matches!(
                key,
                Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight
            );
            if *repeat && !arrow {
                return Some(MenuKey::Consumed);
            }
            if !leader && (modifiers.ctrl || modifiers.alt) && !is_modifier_key(*key) {
                // A Ctrl or Alt key goes on to the program: its repeats too.
                nav.leave();
                nav.drop_repeats = false;
                return None;
            }
            let out = if leader {
                nav.leave();
                MenuKey::Left
            } else {
                menu_key(nav, input.tops, input.open_entries, *key, *modifiers)
            };
            nav.drop_repeats = !nav.is_on();
            Some(out)
        }
        Event::Key { .. } | Event::Text(_) | Event::Ime(_) => Some(MenuKey::Consumed),
        _ => None,
    }
}

/// A modifier key itself (Shift, Ctrl, Alt, Super): pressed while Ctrl or
/// Alt is held, it is the start of a chord, not one, and stays menu mode's
/// (ignored) while it is on. (Its own press carries its modifier on some
/// platforms.)
fn is_modifier_key(key: Key) -> bool {
    matches!(
        key,
        Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::AltLeft
            | Key::AltRight
            | Key::SuperLeft
            | Key::SuperRight
    )
}

/// An event while menu mode is off: drops the repeats of the key that ended
/// the mode, and opens a menu on a menu chord the surface does not keep.
fn off_event(nav: &mut MenuNav, input: &MenuInput<'_>, ev: &Event) -> Option<MenuKey> {
    if nav.drop_repeats {
        match ev {
            Event::Key { repeat: true, .. } => return Some(MenuKey::Consumed),
            Event::Key { pressed: true, .. } => nav.drop_repeats = false,
            _ => {}
        }
    }
    if let Event::Key {
        key,
        pressed: true,
        repeat: false,
        modifiers,
        ..
    } = ev
        && !is_kept(input.kept, *key, *modifiers)
        && let Some(i) = menu_chord(input.tops, input.chords, *key, *modifiers)
    {
        nav.open(i);
        return Some(MenuKey::Consumed);
    }
    None
}
