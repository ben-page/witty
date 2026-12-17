//! The tap on events and a keymap built by hand, with no server; and against fake servers that never answer, where
//! no call on the window's thread may wait.

use std::time::{Duration, Instant};

use x11rb::protocol::Event;
use x11rb::protocol::xkb::{
    GetMapMap, GetMapReply, KTMapEntry, KeySymMap, KeyType, MapNotifyEvent, NewKeyboardNotifyEvent,
    StateNotifyEvent,
};
use x11rb::protocol::xproto::{FocusInEvent, KeyPressEvent, ModMask};

use super::*;
use crate::conformance::{allocations, key_tap_conformance};
use crate::keys::KeypadKey;
use crate::x11::X_DEADLINE;
use crate::x11::fake_server::{Answer, FakeServer, MARGIN, bounded, bounded_for};
use crate::x11::retry::{RETRY_FIRST, just_before};

/// The window the taps watch.
const WINDOW: Window = 0x0020_0001;

// Real modifier bits, as a core event's state carries them.
const SHIFT: u16 = 1;
const MOD1: u16 = 1 << 3;
const MOD2: u16 = 1 << 4;
const MOD4: u16 = 1 << 6;

/// X keycodes (evdev codes plus 8).
const KEY_A: u8 = 38;
const MAIN_5: u8 = 14;
const KEYPAD_4: u8 = 83;

const KP_LEFT: u32 = 0xff96;
const KP_4: u32 = 0xffb4;

/// A keymap: `a` and `5` with one level, keypad 4 as XKB's `KEYPAD` type (Num Lock on Mod2 gives `KP_4`), and the
/// virtual modifiers Num Lock (Mod2), Alt (Mod1) and Super (Mod4).
fn map() -> XkbMap {
    let one_level = KeyType {
        num_levels: 1,
        ..KeyType::default()
    };
    let entry = |mods: u16| KTMapEntry {
        active: true,
        mods_mask: ModMask::from(mods),
        level: 1,
        mods_mods: ModMask::from(mods),
        mods_vmods: 0u16.into(),
    };
    let keypad = KeyType {
        mods_mask: ModMask::from(SHIFT | MOD2),
        mods_mods: ModMask::from(SHIFT | MOD2),
        num_levels: 2,
        map: vec![entry(MOD2), entry(SHIFT)],
        ..KeyType::default()
    };
    let keys: Vec<KeySymMap> = (8..=KEYPAD_4)
        .map(|keycode| {
            let (kt, width, syms) = match keycode {
                KEY_A => (0, 1, vec![u32::from(b'a')]),
                MAIN_5 => (0, 1, vec![u32::from(b'5')]),
                KEYPAD_4 => (1, 2, vec![KP_LEFT, KP_4]),
                _ => (0, 0, vec![]),
            };
            KeySymMap {
                kt_index: [kt; 4],
                group_info: u8::from(!syms.is_empty()),
                width,
                syms,
            }
        })
        .collect();
    let reply = GetMapReply {
        device_id: 3,
        sequence: 1,
        length: 0,
        min_key_code: 8,
        max_key_code: 255,
        first_type: 0,
        n_types: 2,
        total_types: 2,
        first_key_sym: 8,
        total_syms: 0,
        n_key_syms: u8::try_from(keys.len()).expect("few keys"),
        first_key_action: 0,
        total_actions: 0,
        n_key_actions: 0,
        first_key_behavior: 0,
        n_key_behaviors: 0,
        total_key_behaviors: 0,
        first_key_explicit: 0,
        n_key_explicit: 0,
        total_key_explicit: 0,
        first_mod_map_key: 0,
        n_mod_map_keys: 0,
        total_mod_map_keys: 0,
        first_v_mod_map_key: 0,
        n_v_mod_map_keys: 0,
        total_v_mod_map_keys: 0,
        virtual_mods: 0b111u16.into(),
        map: GetMapMap {
            types_rtrn: Some(vec![one_level, keypad]),
            syms_rtrn: Some(keys),
            vmods_rtrn: Some([MOD2, MOD1, MOD4].map(ModMask::from).to_vec()),
            ..GetMapMap::default()
        },
    };
    // Num Lock is virtual modifier 0, Alt 1, Super 2.
    XkbMap::new(&reply, [Some(1), Some(2), None, None, Some(0)]).expect("a usable map")
}

/// A tap with no connection and no helper: its events come by hand.
fn offline() -> X11KeyTap {
    X11KeyTap::idle(
        crate::x11::bounded::Target::unix("/nonexistent"),
        WINDOW,
        KEYS_DEADLINE,
    )
}

/// An offline tap that has its keymap, as after a connect.
fn on() -> X11KeyTap {
    let mut tap = offline();
    let t0 = Instant::now();
    assert_eq!(tap.plan.next(t0), Some(Job::Connect));
    assert!(tap.plan.ended(true, t0), "connected");
    tap.map = Some(map());
    tap
}

fn key_event(keycode: u8, state: u16) -> KeyPressEvent {
    KeyPressEvent {
        detail: keycode,
        event: WINDOW,
        state: state.into(),
        ..KeyPressEvent::default()
    }
}

fn press(keycode: u8, state: u16) -> Event {
    Event::KeyPress(key_event(keycode, state))
}

fn release(keycode: u8, state: u16) -> Event {
    Event::KeyRelease(key_event(keycode, state))
}

fn state_notify(mods: u16) -> Event {
    Event::XkbStateNotify(StateNotifyEvent {
        mods: mods.into(),
        ..StateNotifyEvent::default()
    })
}

fn map_notify() -> Event {
    Event::XkbMapNotify(MapNotifyEvent::default())
}

fn record(key: RecordedKey, action: KeyAction, keycode: u8, mods: KeyMods) -> KeyRecord {
    KeyRecord {
        key,
        action,
        code: u32::from(keycode - 8),
        mods,
    }
}

fn kp(key: KeypadKey) -> RecordedKey {
    RecordedKey::Keypad(key)
}

/// Feeds `events` to `tap` as its connection would, and drains what they recorded.
fn feed(tap: &mut X11KeyTap, events: &[Event]) -> Vec<KeyRecord> {
    for event in events {
        tap.take_event(event);
    }
    let mut out = Vec::new();
    tap.drain(&mut out);
    out
}

#[test]
fn a_keypad_press_and_its_release_make_records() {
    let mut tap = on();
    let got = feed(
        &mut tap,
        &[
            press(KEYPAD_4, MOD2),
            release(KEYPAD_4, MOD2),
            press(KEYPAD_4, 0),
        ],
    );
    assert_eq!(
        got,
        [
            record(
                kp(KeypadKey::Kp4),
                KeyAction::Press,
                KEYPAD_4,
                KeyMods::NUM_LOCK
            ),
            record(
                kp(KeypadKey::Kp4),
                KeyAction::Release,
                KEYPAD_4,
                KeyMods::NUM_LOCK
            ),
            record(
                kp(KeypadKey::Left),
                KeyAction::Press,
                KEYPAD_4,
                KeyMods::EMPTY
            ),
        ]
    );
}

#[test]
fn an_autorepeat_makes_no_record() {
    let mut tap = on();
    let got = feed(
        &mut tap,
        &[
            press(KEYPAD_4, MOD2),
            press(KEYPAD_4, MOD2),
            press(KEYPAD_4, MOD2),
            release(KEYPAD_4, MOD2),
        ],
    );
    let actions: Vec<_> = got.iter().map(|r| r.action).collect();
    assert_eq!(actions, [KeyAction::Press, KeyAction::Release]);
}

#[test]
fn a_main_twin_is_recorded_by_its_place_and_other_keys_are_not() {
    let mut tap = on();
    let got = feed(
        &mut tap,
        &[
            press(KEY_A, 0),
            release(KEY_A, 0),
            press(MAIN_5, SHIFT),
            release(MAIN_5, SHIFT),
        ],
    );
    let five = RecordedKey::MainTwin(KeypadKey::Kp5);
    assert_eq!(
        got,
        [
            record(five, KeyAction::Press, MAIN_5, KeyMods::SHIFT),
            record(five, KeyAction::Release, MAIN_5, KeyMods::SHIFT),
        ]
    );
}

#[test]
fn a_release_with_no_recorded_press_makes_none() {
    let mut tap = on();
    assert_eq!(
        feed(&mut tap, &[release(KEYPAD_4, 0), release(MAIN_5, 0)]),
        []
    );
}

#[test]
fn records_carry_the_modifiers_of_their_own_event() {
    let mut tap = on();
    // The modifiers now say otherwise: the record goes by its event.
    let got = feed(
        &mut tap,
        &[state_notify(SHIFT), press(KEYPAD_4, MOD4 | MOD1)],
    );
    assert_eq!(got[0].mods, KeyMods::SUPER.union(KeyMods::ALT));
}

#[test]
fn a_focus_out_forgets_held_keys() {
    let mut tap = on();
    let focus_out = Event::FocusOut(FocusInEvent::default());
    let got = feed(
        &mut tap,
        &[
            press(KEYPAD_4, MOD2),
            focus_out,
            release(KEYPAD_4, MOD2),
            press(KEYPAD_4, MOD2),
        ],
    );
    let actions: Vec<_> = got.iter().map(|r| r.action).collect();
    assert_eq!(
        actions,
        [KeyAction::Press, KeyAction::Press],
        "no release after the focus left; the next press is a new one"
    );
}

#[test]
fn a_release_keeps_its_presss_name_after_num_lock() {
    let mut tap = on();
    let got = feed(
        &mut tap,
        &[press(KEYPAD_4, MOD2), state_notify(0), release(KEYPAD_4, 0)],
    );
    assert_eq!(
        got,
        [
            record(
                kp(KeypadKey::Kp4),
                KeyAction::Press,
                KEYPAD_4,
                KeyMods::NUM_LOCK
            ),
            record(
                kp(KeypadKey::Kp4),
                KeyAction::Release,
                KEYPAD_4,
                KeyMods::EMPTY
            ),
        ]
    );
}

#[test]
fn state_notify_gives_mods_now_while_the_map_is_there() {
    let mut tap = offline();
    assert_eq!(tap.mods_now(), None, "no connection");
    tap.take_event(&state_notify(MOD4));
    assert_eq!(tap.mods_now(), None, "no map");
    let mut tap = on();
    assert_eq!(tap.mods_now(), Some(KeyMods::EMPTY));
    tap.take_event(&state_notify(MOD4 | MOD2 | SHIFT));
    assert_eq!(
        tap.mods_now(),
        Some(
            KeyMods::SUPER
                .union(KeyMods::NUM_LOCK)
                .union(KeyMods::SHIFT)
        )
    );
}

#[test]
fn an_off_tap_records_nothing() {
    let mut tap = offline();
    assert_eq!(
        feed(&mut tap, &[press(KEYPAD_4, MOD2), release(KEYPAD_4, MOD2)]),
        []
    );
}

#[test]
fn two_map_changes_during_a_read_ask_for_one_more() {
    let mut tap = on();
    let t0 = Instant::now();
    let new_keyboard = Event::XkbNewKeyboardNotify(NewKeyboardNotifyEvent::default());
    assert_eq!(tap.event(&new_keyboard), Needs::KeymapRead);
    assert_eq!(tap.event(&map_notify()), Needs::KeymapRead);
    assert_eq!(tap.event(&press(KEYPAD_4, 0)), Needs::Nothing);
    assert_eq!(tap.plan.next(t0), None, "nothing planned by `event` alone");

    tap.take_event(&map_notify());
    assert_eq!(tap.plan.next(t0), Some(Job::Read));
    tap.take_event(&map_notify());
    tap.take_event(&new_keyboard);
    assert_eq!(tap.plan.next(t0), None, "one read at a time");
    tap.finished(Ok(Done::Read(map())), t0);
    assert_eq!(tap.plan.next(t0), Some(Job::Read), "one more");
    tap.finished(Ok(Done::Read(map())), t0);
    assert_eq!(tap.plan.next(t0), None, "not one each");
    assert!(tap.mods_now().is_some(), "on");
}

#[test]
fn a_failed_read_turns_the_tap_off_until_a_read_succeeds() {
    let mut tap = on();
    let t0 = Instant::now();
    feed(&mut tap, &[press(KEYPAD_4, MOD2)]);
    tap.take_event(&map_notify());
    assert_eq!(tap.plan.next(t0), Some(Job::Read));
    let failed = PlatformError::X11 {
        context: "keymap",
        message: "test".to_owned(),
    };
    tap.finished(Err(failed), t0);
    assert_eq!(tap.mods_now(), None, "off");
    assert_eq!(
        feed(&mut tap, &[release(KEYPAD_4, MOD2), press(KEYPAD_4, MOD2)]),
        [],
        "no record while off"
    );
    assert_eq!(tap.plan.next(just_before(t0 + RETRY_FIRST)), None);
    assert_eq!(tap.plan.next(t0 + RETRY_FIRST), Some(Job::Read));
    tap.finished(Ok(Done::Read(map())), t0 + RETRY_FIRST);
    assert!(tap.mods_now().is_some(), "on again");
    let got = feed(&mut tap, &[release(KEYPAD_4, MOD2), press(KEYPAD_4, MOD2)]);
    assert_eq!(
        got.iter().map(|r| r.action).collect::<Vec<_>>(),
        [KeyAction::Press],
        "the press held while off was forgotten"
    );
}

#[test]
fn a_lost_connection_drops_held_keys_and_queue_and_backs_off() {
    let mut tap = on();
    let t0 = Instant::now();
    tap.take_event(&press(KEYPAD_4, MOD2));
    let lost = PlatformError::X11 {
        context: "key events",
        message: "test".to_owned(),
    };
    tap.lose(t0, &lost);
    assert_eq!(tap.mods_now(), None);
    let mut out = Vec::new();
    tap.drain(&mut out);
    assert_eq!(out, [], "the queue went with the connection");
    assert_eq!(tap.plan.next(just_before(t0 + RETRY_FIRST)), None);
    assert_eq!(tap.plan.next(t0 + RETRY_FIRST), Some(Job::Connect));
}

#[test]
fn a_helper_that_ends_without_an_outcome_counts_as_failed() {
    let mut tap = offline();
    let t0 = Instant::now();
    assert_eq!(tap.plan.next(t0), Some(Job::Connect));
    let (tx, rx) = crossbeam_channel::bounded(1);
    drop(tx);
    tap.helper = Some(rx);
    tap.pump(t0);
    assert!(tap.helper.is_none(), "taken");
    assert_eq!(tap.plan.next(t0), None, "the backoff runs");
}

#[test]
fn x11_key_taps_conform() {
    let mut tap = on();
    for event in [
        press(KEYPAD_4, MOD2),
        press(KEYPAD_4, MOD2),
        state_notify(0),
        press(MAIN_5, 0),
        release(KEYPAD_4, 0),
        release(MAIN_5, 0),
        press(KEY_A, 0),
    ] {
        tap.take_event(&event);
    }
    let five = RecordedKey::MainTwin(KeypadKey::Kp5);
    key_tap_conformance(
        tap,
        &[
            record(
                kp(KeypadKey::Kp4),
                KeyAction::Press,
                KEYPAD_4,
                KeyMods::NUM_LOCK,
            ),
            record(five, KeyAction::Press, MAIN_5, KeyMods::EMPTY),
            record(
                kp(KeypadKey::Kp4),
                KeyAction::Release,
                KEYPAD_4,
                KeyMods::EMPTY,
            ),
            record(five, KeyAction::Release, MAIN_5, KeyMods::EMPTY),
        ],
    );
}

#[test]
fn a_settled_pump_allocates_nothing() {
    let mut tap = on();
    let t0 = Instant::now();
    tap.pump(t0);
    let ((), n) = allocations(|| tap.pump(t0));
    assert_eq!(n, 0, "allocations in a settled pump");
}

#[test]
fn a_helpers_outcome_crosses_threads() {
    fn send<T: Send>() {}
    send::<Outcome>();
}

#[test]
fn a_hung_server_never_holds_the_window_thread() {
    for answer in [Answer::Nothing, Answer::SetupOnly] {
        let server = FakeServer::start(answer);
        let target = server.target();
        let (took, _) = bounded(move || {
            let start = Instant::now();
            let mut tap = X11KeyTap::new(target, WINDOW);
            for _ in 0..10 {
                tap.pump(Instant::now());
            }
            drop(tap);
            Ok(start.elapsed())
        });
        let took = took.expect("no error");
        assert!(
            took < X_DEADLINE / 2,
            "new, ten pumps and the drop took {took:?}"
        );
        // Not joined: the helper thread ends by its own deadline, later.
        drop(server);
    }
}

#[test]
fn one_helper_runs_at_a_time_and_ends_by_its_deadline() {
    let deadline = Duration::from_millis(300);
    let server = FakeServer::start_each(vec![Answer::Nothing, Answer::Nothing]);
    let target = server.target();
    let (result, _) = bounded(move || {
        let mut tap = X11KeyTap::idle(target, WINDOW, deadline);
        let t0 = Instant::now();
        let mut now = t0;
        // Pumps for less than the deadline, each a backoff's maximum later on its clock: only the running helper
        // holds a second one back.
        while t0.elapsed() < deadline / 2 {
            now += Duration::from_secs(3600);
            tap.pump(now);
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    });
    result.expect("no error");
    let (seen, took) = bounded_for(1, move || Ok(server.join_seen()));
    let seen = seen.expect("the server's record");
    assert_eq!(seen.connections, 1, "connections");
    assert!(took < deadline + MARGIN, "the helper ended after {took:?}");
}

#[test]
fn a_helper_against_a_hung_server_fails_by_its_deadline() {
    for answer in [Answer::Nothing, Answer::SetupOnly] {
        let server = FakeServer::start(answer);
        let target = server.target();
        let deadline = Duration::from_millis(300);
        let (result, took) =
            bounded(move || helper::connect(&target, WINDOW, Instant::now() + deadline).map(drop));
        assert!(result.is_err(), "a connection from a hung server");
        assert!(took >= deadline, "gave up after {took:?}");
        server.join();
    }
}
