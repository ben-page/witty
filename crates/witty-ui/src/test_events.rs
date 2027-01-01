//! Input events for tests, built in one place: keys (with their physical
//! key), text, the input method's, and the pointer's.

use egui::{
    Event, ImeEvent, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2,
};

/// `key` pressed or released, a repeat or not, with `modifiers` held.
pub(crate) fn key_event(key: Key, pressed: bool, repeat: bool, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat,
        modifiers,
    }
}

/// A press of `key`, nothing held.
pub(crate) fn press(key: Key) -> Event {
    key_event(key, true, false, Modifiers::NONE)
}

/// A press of `key` with `modifiers` held.
pub(crate) fn press_with(key: Key, modifiers: Modifiers) -> Event {
    key_event(key, true, false, modifiers)
}

/// A release of `key` with `modifiers` held.
pub(crate) fn release(key: Key, modifiers: Modifiers) -> Event {
    key_event(key, false, false, modifiers)
}

/// A press and release of `key` in one frame, nothing held.
pub(crate) fn tap(key: Key) -> Vec<Event> {
    vec![press(key), release(key, Modifiers::NONE)]
}

/// The text a key typed.
pub(crate) fn text(t: &str) -> Event {
    Event::Text(t.to_owned())
}

/// The input method's preedit `t`.
pub(crate) fn preedit(t: &str) -> Event {
    Event::Ime(ImeEvent::Preedit {
        text: t.to_owned(),
        active_range_chars: None,
    })
}

/// The input method's commit of `t`.
pub(crate) fn commit(t: &str) -> Event {
    Event::Ime(ImeEvent::Commit(t.to_owned()))
}

/// `button` pressed or released at `pos` with `modifiers` held.
pub(crate) fn button(
    pos: Pos2,
    button: PointerButton,
    pressed: bool,
    modifiers: Modifiers,
) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers,
    }
}

/// The primary button pressed or released at `pos`, nothing held.
pub(crate) fn primary(pos: Pos2, pressed: bool) -> Event {
    button(pos, PointerButton::Primary, pressed, Modifiers::NONE)
}

/// The events of a primary click at `pos`: the pointer moves there, presses
/// and releases.
#[must_use]
pub(crate) fn click_at(pos: Pos2) -> Vec<Event> {
    vec![
        Event::PointerMoved(pos),
        primary(pos, true),
        primary(pos, false),
    ]
}

/// A wheel turn of one page down, over `at`.
#[must_use]
pub(crate) fn page_down(at: Pos2) -> Vec<Event> {
    vec![
        Event::PointerMoved(at),
        Event::MouseWheel {
            unit: MouseWheelUnit::Page,
            delta: egui::vec2(0.0, -1.0),
            phase: egui::TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        },
    ]
}
