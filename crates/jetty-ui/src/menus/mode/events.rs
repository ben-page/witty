//! Menu mode's raw events: the lone Alt tap, Alt plus a letter, and the
//! pointer and focus events that enter or leave the mode.

use egui::{Event, Key, Modifiers, Pos2};
use jetty_config::{Action, Chord};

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

/// With Alt a chord modifier, Alt plus a top menu's letter opens that menu:
/// `Some(index)`. Alt only: with Ctrl or Shift as well it is a shortcut.
#[must_use]
pub fn alt_letter_opens(tops: &[TopMenu], key: Key, mods: Modifiers) -> Option<usize> {
    if !mods.alt || mods.ctrl || mods.shift || mods.mac_cmd {
        return None;
    }
    let c = key_char(key)?;
    tops.iter().position(|t| t.letter == c)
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
    /// Alt plus a top menu's letter opens it (on when Alt is in `[menus] chord_modifiers`).
    pub alt_letters: bool,
    /// Whether a point is inside an open menu (a click elsewhere leaves).
    pub inside_menu: &'a dyn Fn(Pos2) -> bool,
}

/// One unit of input (a key press with its text), seen before anything else
/// routes it. `None`: not menu mode's, route it as usual. `Some`: menu mode
/// used it (every key and `Text` while the mode is on, and the ones that
/// enter it), a press's text with it.
///
/// Enters on a lone Alt tap (with `alt_tap`) or Alt+letter (with
/// the Alt chord modifier); the leader chord enters through the normal shortcut
/// path. Leaves on the leader chord or an Alt tap while on, on focus loss,
/// and on a pointer press outside the open menus.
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
            let out = if leader {
                nav.leave();
                MenuKey::Left
            } else if let Some(i) = alt_letter(input, *key, *modifiers) {
                nav.open(i);
                MenuKey::Consumed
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

/// An event while menu mode is off: drops the repeats of the key that ended
/// the mode, and opens a menu on Alt+letter (Alt a chord modifier).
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
        && let Some(i) = alt_letter(input, *key, *modifiers)
    {
        nav.open(i);
        return Some(MenuKey::Consumed);
    }
    None
}

/// [`alt_letter_opens`] when `alt_letters` is set.
fn alt_letter(input: &MenuInput<'_>, key: Key, mods: Modifiers) -> Option<usize> {
    if input.alt_letters {
        alt_letter_opens(input.tops, key, mods)
    } else {
        None
    }
}
