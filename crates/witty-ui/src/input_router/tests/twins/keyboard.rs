//! The keyboard the twins' tests type on: keys as egui and the tap report them, and frames of them through a tagger
//! and a router, as the app runs them.

use std::collections::HashSet;

use witty_platform::{KeyAction, KeyRecord, NoKeyTap, RecordedKey};

use super::super::*;

/// A key as egui reports it, the text it types, and what the tap records for it.
#[derive(Clone, Copy)]
pub(super) struct OnKeyboard {
    pub(super) key: Key,
    pub(super) physical: Option<Key>,
    pub(super) text: &'static str,
    pub(super) recorded: RecordedKey,
    pub(super) code: u32,
}

pub(super) const MAIN_5: OnKeyboard = OnKeyboard {
    key: Key::Num5,
    physical: Some(Key::Num5),
    text: "5",
    recorded: RecordedKey::MainTwin(KeypadKey::Kp5),
    code: 6,
};
pub(super) const KP_5: OnKeyboard = OnKeyboard {
    recorded: RecordedKey::Keypad(KeypadKey::Kp5),
    code: 76,
    ..MAIN_5
};
pub(super) const MAIN_4: OnKeyboard = OnKeyboard {
    key: Key::Num4,
    physical: Some(Key::Num4),
    text: "4",
    recorded: RecordedKey::MainTwin(KeypadKey::Kp4),
    code: 5,
};
pub(super) const MAIN_LEFT: OnKeyboard = OnKeyboard {
    key: Key::ArrowLeft,
    physical: Some(Key::ArrowLeft),
    text: "",
    recorded: RecordedKey::MainTwin(KeypadKey::Left),
    code: 105,
};
/// Keypad 4 with Num Lock on, and off.
pub(super) const KP_4: OnKeyboard = OnKeyboard {
    recorded: RecordedKey::Keypad(KeypadKey::Kp4),
    code: 75,
    ..MAIN_4
};
pub(super) const KP_LEFT: OnKeyboard = OnKeyboard {
    key: Key::ArrowLeft,
    text: "",
    recorded: RecordedKey::Keypad(KeypadKey::Left),
    ..KP_4
};

/// One thing a key does in a frame.
#[derive(Clone, Copy)]
pub(super) enum Does {
    /// It goes down, and the tap records it.
    Down(OnKeyboard),
    /// It goes down, and no record comes.
    DownUnseen(OnKeyboard),
    /// It repeats: the tap records nothing.
    Again(OnKeyboard),
    /// It comes up, and the tap records it.
    Up(OnKeyboard),
    /// It comes up, and no record comes.
    UpUnseen(OnKeyboard),
}
pub(super) use Does::{Again, Down, DownUnseen, Up, UpUnseen};

/// What the router sent: the kind, the key and the text.
pub(super) type Sent = (KeyKind, KeyCode, String);

pub(super) fn press(key: KeyCode, text: &str) -> Sent {
    (KeyKind::Press, key, text.to_owned())
}

pub(super) fn again(key: KeyCode, text: &str) -> Sent {
    (KeyKind::Repeat, key, text.to_owned())
}

pub(super) fn up(key: KeyCode) -> Sent {
    (KeyKind::Release, key, String::new())
}

/// What the router sent, all of it keys.
pub(super) fn as_keys(routed: Vec<Routed>) -> Vec<Sent> {
    routed
        .into_iter()
        .map(|r| match r {
            Routed::Key(e) => (e.kind, e.key, e.text.to_string()),
            other => panic!("not a key: {other:?}"),
        })
        .collect()
}

pub(super) const C5: KeyCode = KeyCode::Char('5');
pub(super) const C4: KeyCode = KeyCode::Char('4');
pub(super) const KP5: KeyCode = KeyCode::Named(KeyName::Kp5);
pub(super) const KP4: KeyCode = KeyCode::Named(KeyName::Kp4);
pub(super) const LEFT: KeyCode = KeyCode::Named(KeyName::Left);
pub(super) const KP_LEFT_KEY: KeyCode = KeyCode::Named(KeyName::KpLeft);

/// A window's keyboard: the router and tagger under test, and egui's set of the keys that are down, which is where
/// its repeat flag comes from.
pub(super) struct Keyboard {
    pub(super) router: KeyRouter,
    pub(super) tagger: KeyTagger,
    /// `None`: the platform has no tap.
    pub(super) tap: Option<FakeTap>,
    pub(super) egui_down: HashSet<Key>,
    /// The next frame is the first with the keyboard back: the app drops the records drained in it.
    pub(super) drops_records: bool,
}

impl Keyboard {
    pub(super) fn new() -> Self {
        let tap = FakeTap::default();
        tap.set_mods(Some(KeyMods::NUM_LOCK));
        Self {
            tap: Some(tap),
            ..Self::without_a_tap()
        }
    }

    pub(super) fn without_a_tap() -> Self {
        Self {
            router: KeyRouter::default(),
            tagger: KeyTagger::default(),
            tap: None,
            egui_down: HashSet::new(),
            drops_records: false,
        }
    }

    /// A record that comes with no event in its frame.
    pub(super) fn record(&self, key: OnKeyboard, action: KeyAction) {
        if let Some(tap) = &self.tap {
            tap.push(KeyRecord {
                key: key.recorded,
                action,
                code: key.code,
                mods: KeyMods::NUM_LOCK,
            });
        }
    }

    /// The record of `d`, which came unseen in the frame before.
    pub(super) fn late(&self, d: Does) {
        match d {
            Down(k) | DownUnseen(k) => self.record(k, KeyAction::Press),
            Up(k) | UpUnseen(k) => self.record(k, KeyAction::Release),
            Again(_) => {}
        }
    }

    /// One frame in which the keys do `does`, with `modifiers` held.
    pub(super) fn frame_with(&mut self, does: &[Does], modifiers: Modifiers) -> Vec<Routed> {
        let mut events = Vec::new();
        for d in does {
            match *d {
                Down(k) => self.record(k, KeyAction::Press),
                Up(k) => self.record(k, KeyAction::Release),
                DownUnseen(_) | Again(_) | UpUnseen(_) => {}
            }
            let (k, pressed) = match *d {
                Down(k) | DownUnseen(k) | Again(k) => (k, true),
                Up(k) | UpUnseen(k) => (k, false),
            };
            // As egui's `InputState::begin_pass` does.
            let repeat = if pressed {
                !self.egui_down.insert(k.key)
            } else {
                self.egui_down.remove(&k.key);
                false
            };
            events.push(Event::Key {
                key: k.key,
                physical_key: k.physical,
                pressed,
                repeat,
                modifiers,
            });
            if pressed && !k.text.is_empty() && !modifiers.any() {
                events.push(text(k.text));
            }
        }
        match &self.tap {
            Some(tap) => self.tagger.begin_frame(&mut tap.clone()),
            None => self.tagger.begin_frame(&mut NoKeyTap),
        }
        if std::mem::take(&mut self.drops_records) {
            self.tagger.forget();
        }
        let tagged: Vec<_> = events
            .into_iter()
            .map(|ev| {
                let tag = self.tagger.tag(&ev);
                (ev, tag)
            })
            .collect();
        run_frame(
            &mut self.router,
            &mut self.tagger,
            &tagged,
            &default_bindings(),
        )
    }

    /// One frame in which the keys do `does`.
    pub(super) fn frame(&mut self, does: &[Does]) -> Vec<Sent> {
        as_keys(self.frame_with(does, Modifiers::NONE))
    }

    /// Each of `does` in a frame of its own.
    pub(super) fn frames(&mut self, does: &[Does]) -> Vec<Sent> {
        does.iter().flat_map(|&d| self.frame(&[d])).collect()
    }

    /// Nothing is held in the router.
    pub(super) fn all_up(&self) -> bool {
        self.router.held.is_empty()
    }
}
