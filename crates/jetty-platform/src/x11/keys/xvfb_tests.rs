//! The tap on a private Xvfb (ignored: it needs Xvfb, `setxkbmap` and XTEST), on the test desk (`desk`): beside a
//! client that plays the toolkit, with keys injected by XTEST. Each test runs under a time limit.

use std::thread;
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::xkb::{self, ConnectionExt as _, Group};
use x11rb::protocol::xproto::ConnectionExt as _;

use super::desk::*;
use super::*;
use crate::conformance::allocations;
use crate::keys::{KeypadKey, RecordedKey};
use crate::x11::X_DEADLINE;
use crate::x11::xvfb::run;
#[test]
#[ignore = "needs Xvfb and XTEST"]
fn the_toolkit_still_gets_every_key() {
    limited(|| {
        let desk = Desk::start();
        desk.no_autorepeat();
        let [num_lock, kp4, kp5, five, shift, super_, a] = [
            NUM_LOCK, KP_LEFT, KP_BEGIN, FIVE, SHIFT_L, SUPER_L, LETTER_A,
        ]
        .map(|k| desk.keycode(k));
        // Keypad, main and modifier keys, some held across others; Num Lock on (Shift leaves keypad 4 a 4: X's keypad
        // ignores Shift unless the keymap asks), then off again.
        let steps = [
            (num_lock, true),
            (num_lock, false),
            (kp4, true),
            (kp4, false),
            (kp5, true),
            (five, true),
            (kp5, false),
            (five, false),
            (shift, true),
            (kp4, true),
            (kp4, false),
            (shift, false),
            (super_, true),
            (a, true),
            (a, false),
            (super_, false),
            (num_lock, true),
            (num_lock, false),
            (kp4, true),
            (kp4, false),
        ];
        let typed = |desk: &Desk| -> Vec<Seen> {
            steps
                .iter()
                .map(|&(keycode, down)| desk.key(keycode, down))
                .collect()
        };
        let without = typed(&desk);
        let mut tap = desk.tap();
        let with = typed(&desk);
        assert_eq!(
            with, without,
            "what the owner got with the tap, and without"
        );

        let got = records(&mut tap, "the tap's ten records", |r| r.len() >= 10);
        let five_twin = RecordedKey::MainTwin(KeypadKey::Kp5);
        assert_eq!(
            named(&got),
            [
                (kp(KeypadKey::Kp4), KeyAction::Press),
                (kp(KeypadKey::Kp4), KeyAction::Release),
                (kp(KeypadKey::Kp5), KeyAction::Press),
                (five_twin, KeyAction::Press),
                (kp(KeypadKey::Kp5), KeyAction::Release),
                (five_twin, KeyAction::Release),
                (kp(KeypadKey::Kp4), KeyAction::Press),
                (kp(KeypadKey::Kp4), KeyAction::Release),
                (kp(KeypadKey::Left), KeyAction::Press),
                (kp(KeypadKey::Left), KeyAction::Release),
            ]
        );
    });
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn an_autorepeat_is_one_press() {
    limited(|| {
        let desk = Desk::start();
        let kp5 = desk.keycode(KP_BEGIN);
        let mut tap = desk.tap();
        desk.key(kp5, true);
        for _ in 1..4 {
            let seen = desk.owner_key();
            assert_eq!((seen.keycode, seen.press), (kp5, true), "an autorepeat");
        }
        desk.key(kp5, false);
        let got = records(&mut tap, "the release record", |r| {
            r.iter().any(|r| r.action == KeyAction::Release)
        });
        assert_eq!(
            named(&got),
            [
                (kp(KeypadKey::Begin), KeyAction::Press),
                (kp(KeypadKey::Begin), KeyAction::Release),
            ]
        );
    });
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn num_lock_super_and_shift_reach_the_records() {
    limited(|| {
        let desk = Desk::start();
        desk.no_autorepeat();
        let [num_lock, kp4, shift, super_] =
            [NUM_LOCK, KP_LEFT, SHIFT_L, SUPER_L].map(|k| desk.keycode(k));
        let mut tap = desk.tap();
        desk.tap_key(num_lock);
        desk.tap_key(kp4);
        desk.tap_key(num_lock);
        desk.tap_key(kp4);
        desk.key(super_, true);
        desk.tap_key(kp4);
        desk.key(super_, false);
        desk.key(shift, true);
        desk.tap_key(kp4);
        desk.key(shift, false);
        let got = records(&mut tap, "eight records", |r| r.len() >= 8);
        let presses: Vec<_> = got
            .iter()
            .filter(|r| r.action == KeyAction::Press)
            .map(|r| (r.key, r.mods))
            .collect();
        assert_eq!(
            presses,
            [
                (kp(KeypadKey::Kp4), KeyMods::NUM_LOCK),
                (kp(KeypadKey::Left), KeyMods::EMPTY),
                (kp(KeypadKey::Left), KeyMods::SUPER),
                // X's keypad ignores Shift unless the keymap asks (`numpad:microsoft`).
                (kp(KeypadKey::Left), KeyMods::SHIFT),
            ]
        );
    });
}

#[test]
#[ignore = "needs Xvfb, setxkbmap and XTEST"]
fn a_new_keymap_is_read() {
    limited(|| {
        let desk = Desk::start();
        desk.no_autorepeat();
        let kp4 = desk.keycode(KP_LEFT);
        let mut tap = desk.tap();
        desk.tap_key(kp4);
        let before = records(&mut tap, "a release", |r| r.len() >= 2);
        assert_eq!(before[0].key, kp(KeypadKey::Left), "before: no Num Lock");
        let reads = tap.reads;
        run(
            "setxkbmap",
            &["-display", &desk.xvfb.display, "-option", "numpad:mac"],
        );
        // The tap reads the new keymap beside the window: each try types keypad 4 until its name follows the map.
        until("keypad 4 named Kp4 by the new keymap", WAIT, || {
            desk.tap_key(kp4);
            let got = records(&mut tap, "a release", |r| r.len() >= 2);
            (got[0].key == kp(KeypadKey::Kp4)).then_some(())
        });
        assert!(tap.reads > reads, "no keymap read");
        assert_eq!(tap.mods_now(), Some(KeyMods::EMPTY), "still on");
    });
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn a_changed_key_mapping_is_read() {
    limited(|| {
        let desk = Desk::start();
        desk.no_autorepeat();
        let kp4 = desk.keycode(KP_LEFT);
        let mut tap = desk.tap();
        desk.tap_key(kp4);
        let before = records(&mut tap, "a release", |r| r.len() >= 2);
        assert_eq!(before[0].key, kp(KeypadKey::Left), "before: no Num Lock");
        let reads = tap.reads;
        // As `xmodmap` does: keypad 4 types `KP_4` at every level. XKB sends a `MapNotify`.
        let per = desk
            .owner
            .get_keyboard_mapping(kp4, 1)
            .expect("GetKeyboardMapping")
            .reply()
            .expect("GetKeyboardMapping's reply")
            .keysyms_per_keycode;
        desk.injector
            .change_keyboard_mapping(1, kp4, per, &vec![KP_4; usize::from(per)])
            .expect("ChangeKeyboardMapping")
            .check()
            .expect("the mapping changed");
        until("keypad 4 named Kp4 by the changed mapping", WAIT, || {
            desk.tap_key(kp4);
            let got = records(&mut tap, "a release", |r| r.len() >= 2);
            (got[0].key == kp(KeypadKey::Kp4)).then_some(())
        });
        assert!(tap.reads > reads, "no keymap read");
    });
}

#[test]
#[ignore = "needs Xvfb, setxkbmap and XTEST"]
fn a_group_switch_needs_no_read() {
    limited(|| {
        let desk = Desk::with_layout(Some("us,ru"));
        desk.no_autorepeat();
        let kp4 = desk.keycode(KP_LEFT);
        let mut tap = desk.tap();
        let reads = tap.reads;
        for (lock, expected) in [(Group::M2, 1), (Group::M4, 1), (Group::M1, 0)] {
            desk.injector
                .xkb_latch_lock_state(
                    xkb::ID::USE_CORE_KBD.into(),
                    0u8.into(),
                    0u8.into(),
                    true,
                    lock,
                    0u8.into(),
                    false,
                    0,
                )
                .expect("LatchLockState")
                .check()
                .expect("the group locked");
            let seen = desk.key(kp4, true);
            desk.key(kp4, false);
            // A client that asked for XKB gets the effective group in bits 13 and 14 of a core event's state, already
            // within the keymap's two groups (group 4 wraps to 2).
            assert_eq!(
                (seen.state >> 13) & 0b11,
                expected,
                "the group in the state of a key locked to {lock:?}"
            );
            let got = records(&mut tap, "a release", |r| r.len() >= 2);
            assert_eq!(
                named(&got),
                [
                    (kp(KeypadKey::Left), KeyAction::Press),
                    (kp(KeypadKey::Left), KeyAction::Release),
                ],
                "keypad 4 in group {expected}"
            );
        }
        assert_eq!(tap.reads, reads, "a keymap read after a group switch");
    });
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn focus_away_with_a_key_held() {
    limited(|| {
        let desk = Desk::start();
        desk.no_autorepeat();
        let kp4 = desk.keycode(KP_LEFT);
        let mut tap = desk.tap();
        desk.key(kp4, true);
        desk.focus(desk.other);
        // Its release goes to the other window, whose key events the owner gets too: waited for there.
        desk.key(kp4, false);
        desk.focus(desk.window);
        desk.tap_key(kp4);
        let got = records(&mut tap, "a release record", |r| {
            r.iter().any(|r| r.action == KeyAction::Release)
        });
        assert_eq!(
            named(&got),
            [
                (kp(KeypadKey::Left), KeyAction::Press),
                (kp(KeypadKey::Left), KeyAction::Press),
                (kp(KeypadKey::Left), KeyAction::Release),
            ],
            "no release record while away; the next press is recorded"
        );
    });
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn a_gone_window_stops_the_tap_for_good() {
    limited(|| {
        let desk = Desk::start();
        let target = Target::parse(Some(&desk.xvfb.display)).expect("the display parses");
        // An id of the owner's that names no window: `ChangeWindowAttributes` fails with `BadWindow`.
        let gone = desk.owner.generate_id().expect("an id");
        let mut tap = X11KeyTap::new(target, gone);
        until("the setup to end", WAIT, || {
            tap.pump(Instant::now());
            tap.helper.is_none().then_some(())
        });
        assert_eq!(tap.mods_now(), None, "off");
        let much_later = Instant::now() + Duration::from_hours(24);
        tap.pump(much_later);
        assert!(tap.helper.is_none(), "a try after a gone window");
        assert_eq!(
            tap.plan.next(much_later),
            None,
            "a try planned after a gone window"
        );
    });
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn a_dead_server_turns_the_tap_off() {
    limited(|| {
        let mut desk = Desk::start();
        let mut tap = desk.tap();
        desk.xvfb.stop();
        let mut slowest = Duration::ZERO;
        let mut pump = |tap: &mut X11KeyTap| {
            let start = Instant::now();
            tap.pump(Instant::now());
            slowest = slowest.max(start.elapsed());
        };
        until("the tap to turn off", WAIT, || {
            pump(&mut tap);
            tap.mods_now().is_none().then_some(())
        });
        // And it stays off: its tries to connect again run on the helper thread.
        for _ in 0..50 {
            pump(&mut tap);
            thread::sleep(POLL);
        }
        assert_eq!(tap.mods_now(), None);
        assert!(
            slowest < X_DEADLINE / 10,
            "the slowest pump took {slowest:?}"
        );
    });
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn a_settled_pump_on_a_live_connection_allocates_nothing() {
    limited(|| {
        let desk = Desk::start();
        let mut tap = desk.tap();
        let now = Instant::now();
        for _ in 0..3 {
            tap.pump(now);
        }
        let ((), n) = allocations(|| tap.pump(now));
        assert_eq!(n, 0, "allocations in a settled pump");
    });
}
