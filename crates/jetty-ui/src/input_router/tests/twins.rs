//! A main key and its keypad twin held together: each gets its own press, repeats and release. The tagger matches a
//! fake tap's records, and egui's repeat flags are the ones egui gives. Single cases here; `every_order` runs every
//! short order of two twins' events, in every cut into frames.

use std::collections::HashSet;

use jetty_platform::{KeyAction, KeyRecord, NoKeyTap, RecordedKey};

use super::*;

/// A key as egui reports it, the text it types, and what the tap records for it.
#[derive(Clone, Copy)]
struct OnKeyboard {
    key: Key,
    physical: Option<Key>,
    text: &'static str,
    recorded: RecordedKey,
    code: u32,
}

const MAIN_5: OnKeyboard = OnKeyboard {
    key: Key::Num5,
    physical: Some(Key::Num5),
    text: "5",
    recorded: RecordedKey::MainTwin(KeypadKey::Kp5),
    code: 6,
};
const KP_5: OnKeyboard = OnKeyboard {
    recorded: RecordedKey::Keypad(KeypadKey::Kp5),
    code: 76,
    ..MAIN_5
};
const MAIN_4: OnKeyboard = OnKeyboard {
    key: Key::Num4,
    physical: Some(Key::Num4),
    text: "4",
    recorded: RecordedKey::MainTwin(KeypadKey::Kp4),
    code: 5,
};
const MAIN_LEFT: OnKeyboard = OnKeyboard {
    key: Key::ArrowLeft,
    physical: Some(Key::ArrowLeft),
    text: "",
    recorded: RecordedKey::MainTwin(KeypadKey::Left),
    code: 105,
};
/// Keypad 4 with Num Lock on, and off.
const KP_4: OnKeyboard = OnKeyboard {
    recorded: RecordedKey::Keypad(KeypadKey::Kp4),
    code: 75,
    ..MAIN_4
};
const KP_LEFT: OnKeyboard = OnKeyboard {
    key: Key::ArrowLeft,
    text: "",
    recorded: RecordedKey::Keypad(KeypadKey::Left),
    ..KP_4
};

/// One thing a key does in a frame.
#[derive(Clone, Copy)]
enum Does {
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
use Does::{Again, Down, DownUnseen, Up, UpUnseen};

/// What the router sent: the kind, the key and the text.
type Sent = (KeyKind, KeyCode, String);

fn press(key: KeyCode, text: &str) -> Sent {
    (KeyKind::Press, key, text.to_owned())
}

fn again(key: KeyCode, text: &str) -> Sent {
    (KeyKind::Repeat, key, text.to_owned())
}

fn up(key: KeyCode) -> Sent {
    (KeyKind::Release, key, String::new())
}

/// What the router sent, all of it keys.
fn as_keys(routed: Vec<Routed>) -> Vec<Sent> {
    routed
        .into_iter()
        .map(|r| match r {
            Routed::Key(e) => (e.kind, e.key, e.text.to_string()),
            other => panic!("not a key: {other:?}"),
        })
        .collect()
}

const C5: KeyCode = KeyCode::Char('5');
const C4: KeyCode = KeyCode::Char('4');
const KP5: KeyCode = KeyCode::Named(KeyName::Kp5);
const KP4: KeyCode = KeyCode::Named(KeyName::Kp4);
const LEFT: KeyCode = KeyCode::Named(KeyName::Left);
const KP_LEFT_KEY: KeyCode = KeyCode::Named(KeyName::KpLeft);

/// A window's keyboard: the router and tagger under test, and egui's set of the keys that are down, which is where
/// its repeat flag comes from.
struct Keyboard {
    router: KeyRouter,
    tagger: KeyTagger,
    /// `None`: the platform has no tap.
    tap: Option<FakeTap>,
    egui_down: HashSet<Key>,
}

impl Keyboard {
    fn new() -> Self {
        let tap = FakeTap::default();
        tap.set_mods(Some(KeyMods::NUM_LOCK));
        Self {
            tap: Some(tap),
            ..Self::without_a_tap()
        }
    }

    fn without_a_tap() -> Self {
        Self {
            router: KeyRouter::default(),
            tagger: KeyTagger::default(),
            tap: None,
            egui_down: HashSet::new(),
        }
    }

    /// A record that comes with no event in its frame.
    fn record(&self, key: OnKeyboard, action: KeyAction) {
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
    fn late(&self, d: Does) {
        match d {
            Down(k) | DownUnseen(k) => self.record(k, KeyAction::Press),
            Up(k) | UpUnseen(k) => self.record(k, KeyAction::Release),
            Again(_) => {}
        }
    }

    /// One frame in which the keys do `does`, with `modifiers` held.
    fn frame_with(&mut self, does: &[Does], modifiers: Modifiers) -> Vec<Routed> {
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
    fn frame(&mut self, does: &[Does]) -> Vec<Sent> {
        as_keys(self.frame_with(does, Modifiers::NONE))
    }

    /// Each of `does` in a frame of its own.
    fn frames(&mut self, does: &[Does]) -> Vec<Sent> {
        does.iter().flat_map(|&d| self.frame(&[d])).collect()
    }

    /// Nothing is held in the router.
    fn all_up(&self) -> bool {
        self.router.held.is_empty()
    }
}

/// `one` down, then its twin `two`; `one` up while `two` repeats; `two` up.
const fn one_then_two(one: OnKeyboard, two: OnKeyboard) -> [Does; 6] {
    [
        Down(one),
        Down(two),
        Up(one),
        Again(two),
        Again(two),
        Up(two),
    ]
}

#[test]
fn main_then_keypad_then_main_up_first() {
    let want = [
        press(C5, "5"),
        press(KP5, "5"),
        up(C5),
        again(KP5, "5"),
        again(KP5, "5"),
        up(KP5),
    ];
    let mut k = Keyboard::new();
    assert_eq!(k.frames(&one_then_two(MAIN_5, KP_5)), want);
    assert!(k.all_up());
    assert_eq!(
        Keyboard::new().frame(&one_then_two(MAIN_5, KP_5)),
        want,
        "in one frame"
    );
}

#[test]
fn keypad_then_main_then_keypad_up_first() {
    let want = [
        press(KP5, "5"),
        press(C5, "5"),
        up(KP5),
        again(C5, "5"),
        again(C5, "5"),
        up(C5),
    ];
    let mut k = Keyboard::new();
    assert_eq!(k.frames(&one_then_two(KP_5, MAIN_5)), want);
    assert!(k.all_up());
    assert_eq!(
        Keyboard::new().frame(&one_then_two(KP_5, MAIN_5)),
        want,
        "in one frame"
    );
}

#[test]
fn the_second_twin_up_first_leaves_the_first_held() {
    for (one, two, first, second) in [(MAIN_5, KP_5, C5, KP5), (KP_5, MAIN_5, KP5, C5)] {
        let mut k = Keyboard::new();
        assert_eq!(
            k.frames(&[Down(one), Down(two), Again(two), Up(two), Up(one)]),
            [
                press(first, "5"),
                press(second, "5"),
                again(second, "5"),
                up(second),
                up(first),
            ]
        );
    }
}

#[test]
fn an_autorepeat_and_its_release_in_one_frame() {
    // egui calls the autorepeat a first press, since the main 5 came up, and the frame's release is tagged before the
    // autorepeat is routed.
    let mut k = Keyboard::new();
    k.frames(&[Down(MAIN_5), Down(KP_5), Up(MAIN_5)]);
    assert_eq!(
        k.frame(&[Again(KP_5), Up(KP_5)]),
        [again(KP5, "5"), up(KP5)]
    );
    assert!(k.all_up());
    // And pressed again in that frame.
    k.frames(&[Down(MAIN_5), Down(KP_5), Up(MAIN_5)]);
    assert_eq!(
        k.frame(&[Again(KP_5), Up(KP_5), Down(KP_5), Again(KP_5)]),
        [again(KP5, "5"), up(KP5), press(KP5, "5"), again(KP5, "5")]
    );
    assert_eq!(k.frame(&[Up(KP_5)]), [up(KP5)]);
}

#[test]
fn a_release_of_a_shortcuts_twin_releases_nothing() {
    let mut k = Keyboard::new();
    assert_eq!(k.frame(&[Down(KP_5)]), [press(KP5, "5")]);
    // Ctrl+Alt+5 is a default binding, so the program gets no press of it.
    let chord = Modifiers::CTRL | Modifiers::ALT;
    assert_eq!(
        k.frame_with(&[Down(MAIN_5)], chord),
        [Routed::Action(Action::GoToTab5)]
    );
    assert_eq!(k.frame(&[Up(MAIN_5)]), []);
    assert_eq!(k.frame(&[Up(KP_5)]), [up(KP5)]);
}

#[test]
fn a_navigation_twin_keeps_its_name() {
    // Num Lock off: the main Left arrow and Keypad 4 have one egui key and two physical keys.
    let mut k = Keyboard::new();
    assert_eq!(
        k.frames(&one_then_two(MAIN_LEFT, KP_LEFT)),
        [
            press(LEFT, ""),
            press(KP_LEFT_KEY, ""),
            up(LEFT),
            again(KP_LEFT_KEY, ""),
            again(KP_LEFT_KEY, ""),
            up(KP_LEFT_KEY),
        ]
    );
    assert_eq!(
        k.frames(&[Down(MAIN_LEFT), Down(KP_LEFT), Up(KP_LEFT), Up(MAIN_LEFT)]),
        [
            press(LEFT, ""),
            press(KP_LEFT_KEY, ""),
            up(KP_LEFT_KEY),
            up(LEFT)
        ]
    );
    // The main 4 and Keypad 4: two egui keys and one physical key.
    assert_eq!(
        k.frames(&one_then_two(MAIN_4, KP_LEFT)),
        [
            press(C4, "4"),
            press(KP_LEFT_KEY, ""),
            up(C4),
            again(KP_LEFT_KEY, ""),
            again(KP_LEFT_KEY, ""),
            up(KP_LEFT_KEY),
        ]
    );
    assert_eq!(
        k.frames(&[Down(MAIN_4), Down(KP_LEFT), Up(KP_LEFT), Up(MAIN_4)]),
        [
            press(C4, "4"),
            press(KP_LEFT_KEY, ""),
            up(KP_LEFT_KEY),
            up(C4)
        ]
    );
    assert!(k.all_up());
}

#[test]
fn a_twin_typed_by_place_on_a_french_layout() {
    // The 5's place types `(`, which egui has no key for: it names it by the place.
    let main = OnKeyboard {
        text: "(",
        ..MAIN_5
    };
    let mut k = Keyboard::new();
    assert_eq!(
        k.frames(&one_then_two(KP_5, main)),
        [
            press(KP5, "5"),
            press(C5, "("),
            up(KP5),
            again(C5, "("),
            again(C5, "("),
            up(C5),
        ]
    );
}

#[test]
fn the_release_follows_num_lock_changed_while_held() {
    let mut k = Keyboard::new();
    assert_eq!(k.frame(&[Down(KP_4)]), [press(KP4, "4")]);
    assert_eq!(k.frame(&[Up(KP_LEFT)]), [up(KP4)]);
    assert!(k.all_up());
}

#[test]
fn repeats_after_num_lock_changed_start_no_press() {
    // Off while held: the key types nothing more. On while held: it types its digit, and no more arrows.
    let mut k = Keyboard::new();
    assert_eq!(
        k.frames(&[Down(KP_4), Again(KP_LEFT), Again(KP_LEFT), Up(KP_LEFT)]),
        [press(KP4, "4"), up(KP4)]
    );
    assert!(k.all_up());
    assert_eq!(k.frame(&[Down(KP_LEFT)]), [press(KP_LEFT_KEY, "")]);
    for _ in 0..2 {
        assert_eq!(
            k.frame_with(&[Again(KP_4)], Modifiers::NONE),
            [Routed::Text("4".into())]
        );
    }
    assert_eq!(k.frame(&[Up(KP_4)]), [up(KP_LEFT_KEY)]);
    assert!(k.all_up());
    // The decimal key, which has no physical key in egui.
    let decimal = OnKeyboard {
        key: Key::Period,
        physical: None,
        text: ".",
        recorded: RecordedKey::Keypad(KeypadKey::Decimal),
        code: 83,
    };
    let as_delete = OnKeyboard {
        key: Key::Delete,
        text: "",
        ..decimal
    };
    let kp_decimal = named(KeyName::KpDecimal);
    assert_eq!(
        k.frames(&[
            Down(decimal),
            Again(as_delete),
            Again(as_delete),
            Up(as_delete)
        ]),
        [press(kp_decimal, "."), up(kp_decimal)]
    );
    assert!(k.all_up());
}

#[test]
fn a_modifier_that_changes_what_a_held_twin_types_does_not_rename_it() {
    // A French 6 types `-`, with Shift `6`: its repeats keep the press's name, which its release has too.
    let dash = OnKeyboard {
        key: Key::Minus,
        physical: Some(Key::Num6),
        text: "-",
        recorded: RecordedKey::MainTwin(KeypadKey::Kp6),
        code: 7,
    };
    let six = OnKeyboard {
        key: Key::Num6,
        text: "6",
        ..dash
    };
    let minus = KeyCode::Char('-');
    let mut k = Keyboard::new();
    assert_eq!(
        k.frames(&[Down(dash), Again(six), Again(six), Up(six)]),
        [
            press(minus, "-"),
            again(minus, "6"),
            again(minus, "6"),
            up(minus)
        ]
    );
    assert!(k.all_up());
}

#[test]
fn with_no_tap_everything_is_as_before() {
    let want = [
        press(C5, "5"),
        again(C5, "5"),
        up(C5),
        press(C5, "5"),
        again(C5, "5"),
        up(C5),
    ];
    let mut k = Keyboard::without_a_tap();
    assert_eq!(k.frames(&one_then_two(MAIN_5, KP_5)), want);
    assert!(k.all_up());
}

#[test]
fn with_no_tap_two_keys_of_one_place_each_come_up() {
    // The 4 and, with Num Lock off, Keypad 4: egui has a key for each, and one physical key.
    let mut k = Keyboard::without_a_tap();
    assert_eq!(
        k.frames(&[Down(MAIN_4), Down(KP_LEFT), Up(MAIN_4), Up(KP_LEFT)]),
        [press(C4, "4"), press(LEFT, ""), up(C4), up(LEFT)]
    );
    assert!(k.all_up());
}

#[test]
fn a_twin_with_no_record_still_comes_up() {
    // Keypad 5's press had no record, so it went as a main 5; its release has one.
    let mut k = Keyboard::new();
    assert_eq!(k.frame(&[DownUnseen(KP_5)]), [press(C5, "5")]);
    // Its record would still be late in this frame, and the main 5's would be taken for it.
    assert_eq!(k.frame(&[]), []);
    assert_eq!(
        k.frames(&[Down(MAIN_5), Up(MAIN_5), Up(KP_5)]),
        [press(C5, "5"), up(C5), up(C5)]
    );
    assert!(k.all_up());
    // Its release has none: the newest at its place comes up, and then the other.
    assert_eq!(
        k.frames(&[Down(MAIN_5), Down(KP_5), UpUnseen(KP_5), Up(MAIN_5)]),
        [press(C5, "5"), press(KP5, "5"), up(KP5), up(C5)]
    );
    assert!(k.all_up());
}

#[test]
fn a_press_whose_release_was_lost_comes_up_with_its_twin() {
    // The main 5's release has no record, so it releases Keypad 5, the newest there. Its record comes later than any
    // event could claim it. Keypad 5's release then finds its own press gone, and the main 5's still held.
    let mut k = Keyboard::new();
    k.frames(&[Down(MAIN_5), Down(KP_5)]);
    assert_eq!(k.frame(&[UpUnseen(MAIN_5)]), [up(KP5)]);
    k.record(MAIN_5, KeyAction::Release);
    for _ in 0..3 {
        assert_eq!(k.frame(&[]), []);
    }
    assert_eq!(k.frame(&[Up(KP_5)]), [up(C5)]);
    assert!(k.all_up());
}

#[test]
fn a_press_after_both_twins_were_lost_is_one_press() {
    // The window lost the keyboard with both held: no release came, and egui and the tagger forgot them.
    for (pressed, other) in [(C5, KP5), (KP5, C5)] {
        let key = if pressed == C5 { MAIN_5 } else { KP_5 };
        for seen in [true, false] {
            let mut k = Keyboard::new();
            k.frames(&[Down(MAIN_5), Down(KP_5)]);
            k.tagger.forget();
            k.egui_down.clear();
            let name = if seen { pressed } else { C5 };
            let down = if seen { Down(key) } else { DownUnseen(key) };
            assert_eq!(k.frame(&[down]), [press(name, "5")]);
            // Its release also releases what the program still holds.
            let got = k.frame(&[Up(key)]);
            assert_eq!(got[0], up(name), "{key:?} {seen}", key = key.recorded);
            assert_eq!(got.len(), 2, "{got:?}");
            assert!(got.contains(&up(other)) || got.contains(&up(pressed)));
            assert!(k.all_up());
        }
    }
}

mod every_order;
