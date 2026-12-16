//! The key router's tests: the shared helpers here, and the cases by what they cover: `text` (typed
//! text and shortcuts), `presses` (releases, repeats, modifiers, bindings), `keypad` (tagged keypad keys), `twins` (a
//! main key and its keypad twin held together).

use super::*;
use crate::input::key_event;
use crate::key_tags::{FakeTap, KeyTag};
use crate::key_units::{UnitAt, covers, pair_keys, tag_bare_texts};
use crate::test_events::{press_with, release, text};
use jetty_config::default_bindings;
use jetty_platform::{KeyMods, KeypadKey};
use jetty_protocol::KeyName;

/// Feeds the events through a router as the app does, then ends the frame.
pub(super) fn run_with(router: &mut KeyRouter, events: &[Event]) -> Vec<Routed> {
    let untagged: Vec<_> = events.iter().map(|ev| (ev.clone(), None)).collect();
    run_tagged_with(router, &untagged, &default_bindings())
}

/// [`run_with`] for events with the key tagger's tags, under `bindings`.
pub(super) fn run_tagged_with(
    router: &mut KeyRouter,
    events: &[(Event, Option<KeyTag>)],
    bindings: &[(Chord, Action)],
) -> Vec<Routed> {
    run_frame(router, &mut KeyTagger::default(), events, bindings)
}

/// One frame of `events` with their tags through `router`, with `tagger` (begun by the caller) for the
/// platform's modifiers and Keypad `*`.
pub(super) fn run_frame(
    router: &mut KeyRouter,
    tagger: &mut KeyTagger,
    events: &[(Event, Option<KeyTag>)],
    bindings: &[(Chord, Action)],
) -> Vec<Routed> {
    run_profiles(router, tagger, events, bindings, &[])
}

/// [`run_frame`] with `profile_bindings` too: pairs the frame's events into units, tags their bare texts and
/// routes each unit, as the app does.
pub(super) fn run_profiles(
    router: &mut KeyRouter,
    tagger: &mut KeyTagger,
    events: &[(Event, Option<KeyTag>)],
    bindings: &[(Chord, Action)],
    profile_bindings: &[(Chord, usize)],
) -> Vec<Routed> {
    let (events, tags): (Vec<Event>, Vec<Option<KeyTag>>) = events.iter().cloned().unzip();
    let mut units = Vec::new();
    pair_keys(&events, &tags, &mut units);
    tag_bare_texts(&events, &mut units, tagger);
    let mut out = Vec::new();
    for unit in units.iter().filter_map(|u| u.unit(&events)) {
        router.owed_release(&unit, tagger, &mut out);
        router.route(&unit, tagger, bindings, profile_bindings, &mut out);
    }
    router.finish_frame(tagger, &mut out);
    out
}

/// One frame of untagged `events` under `bindings` and `profile_bindings`.
pub(super) fn run_bound(
    events: &[Event],
    bindings: &[(Chord, Action)],
    profile_bindings: &[(Chord, usize)],
) -> Vec<Routed> {
    let untagged: Vec<_> = events.iter().map(|ev| (ev.clone(), None)).collect();
    run_profiles(
        &mut KeyRouter::default(),
        &mut KeyTagger::default(),
        &untagged,
        bindings,
        profile_bindings,
    )
}

pub(super) fn run_tagged(events: &[(Event, Option<KeyTag>)]) -> Vec<Routed> {
    run_tagged_with(&mut KeyRouter::default(), events, &default_bindings())
}

/// The tag a keypad press of `key` gets, Num Lock on.
pub(super) fn kp(key: KeypadKey) -> KeyTag {
    KeyTag {
        key: key.into(),
        code: 84,
        mods: KeyMods::NUM_LOCK,
    }
}

/// A keypad key event as the router should send it: no base layout key (it names a character key).
pub(super) fn keypad(name: KeyName, mods: u8, kind: KeyKind, text: &str) -> Routed {
    let mut e = KeyEvent::new(KeyCode::Named(name), kind);
    e.mods = mods;
    e.text = jetty_protocol::WireText::try_new(text).expect("within the cap");
    Routed::Key(e)
}

pub(super) fn repeat_of(key: Key, physical: Key) -> Event {
    Event::Key {
        key,
        physical_key: Some(physical),
        pressed: true,
        repeat: true,
        modifiers: Modifiers::NONE,
    }
}

pub(super) fn run(events: &[Event]) -> Vec<Routed> {
    run_with(&mut KeyRouter::default(), events)
}

/// A key event as the router should send it.
pub(super) fn sent(code: KeyCode, mods: u8, kind: KeyKind, text: &str) -> Routed {
    let mut e = KeyEvent::new(code, kind);
    e.mods = mods;
    e.text = jetty_protocol::WireText::try_new(text).expect("within the cap");
    e.base_layout = match code {
        KeyCode::Char(c) => Some(c),
        KeyCode::Named(_) => None,
    };
    Routed::Key(e)
}

pub(super) fn named(name: KeyName) -> KeyCode {
    KeyCode::Named(name)
}

#[test]
fn clipboard_events_are_ignored() {
    assert_eq!(run(&[Event::Copy, Event::Cut]), Vec::new());
}

#[test]
fn resize_keys_map_arrows_steps_and_finish() {
    let none = Modifiers::NONE;
    let shift = Modifiers::SHIFT;
    assert_eq!(
        resize_key(Key::ArrowLeft, none),
        ResizeKey::Nudge(FocusDir::Left, 1)
    );
    assert_eq!(
        resize_key(Key::ArrowDown, shift),
        ResizeKey::Nudge(FocusDir::Down, 5)
    );
    assert_eq!(
        resize_key(Key::ArrowUp, none),
        ResizeKey::Nudge(FocusDir::Up, 1)
    );
    assert_eq!(
        resize_key(Key::ArrowRight, shift),
        ResizeKey::Nudge(FocusDir::Right, 5)
    );
    assert_eq!(resize_key(Key::Enter, none), ResizeKey::Finish);
    assert_eq!(resize_key(Key::Escape, shift), ResizeKey::Finish);
    assert_eq!(resize_key(Key::A, none), ResizeKey::Other);
    assert_eq!(resize_key(Key::ArrowLeft, Modifiers::ALT), ResizeKey::Other);
}

mod keypad;
mod presses;
mod text;
mod twins;
