//! The tap on a private Xvfb (ignored: it needs Xvfb, `setxkbmap` and XTEST), beside an "owner" client that plays
//! the toolkit: winit's core event mask on its window, XKB's detectable autorepeat and winit's `XInput` 2 events
//! (focus among them). A third connection injects keys with XTEST. An XTEST request is answered before its event is
//! delivered, so each key waits, bounded, for the owner to see its event.

use std::thread;
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{self, ConnectionExt as _, XIEventMask};
use x11rb::protocol::xkb::{self, ConnectionExt as _, Group, PerClientFlag};
use x11rb::protocol::xproto::{
    AutoRepeatMode, ChangeKeyboardControlAux, ConnectionExt as _, CreateWindowAux, EventMask,
    InputFocus, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::*;
use crate::conformance::allocations;
use crate::keys::KeypadKey;
use crate::x11::X_DEADLINE;
use crate::x11::xvfb::{Xvfb, run};

/// How long one step may take: a key reaching the owner, the tap getting ready, a new keymap read.
const WAIT: Duration = Duration::from_secs(10);
/// How often a bounded wait looks again.
const POLL: Duration = Duration::from_millis(2);

// Keysyms.
const NUM_LOCK: u32 = 0xff7f;
const SHIFT_L: u32 = 0xffe1;
const SUPER_L: u32 = 0xffeb;
/// Keypad 4's first level.
const KP_LEFT: u32 = 0xff96;
/// Keypad 4's second level.
const KP_4: u32 = 0xffb4;
/// Keypad 5's first level.
const KP_BEGIN: u32 = 0xff9d;
const FIVE: u32 = 0x35;
const LETTER_A: u32 = 0x61;

/// The core event mask winit gives its windows.
fn winit_mask() -> EventMask {
    EventMask::EXPOSURE
        | EventMask::STRUCTURE_NOTIFY
        | EventMask::VISIBILITY_CHANGE
        | EventMask::KEY_PRESS
        | EventMask::KEY_RELEASE
        | EventMask::KEYMAP_STATE
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::POINTER_MOTION
        | EventMask::PROPERTY_CHANGE
}

/// The `XInput` 2 events winit selects on its windows.
fn winit_xi_mask() -> XIEventMask {
    XIEventMask::MOTION
        | XIEventMask::BUTTON_PRESS
        | XIEventMask::BUTTON_RELEASE
        | XIEventMask::ENTER
        | XIEventMask::LEAVE
        | XIEventMask::FOCUS_IN
        | XIEventMask::FOCUS_OUT
        | XIEventMask::TOUCH_BEGIN
        | XIEventMask::TOUCH_UPDATE
        | XIEventMask::TOUCH_END
}

/// Calls `f` every [`POLL`] until it gives a value; fails the test, naming `what`, after `within`.
fn until<T>(what: &str, within: Duration, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + within;
    loop {
        if let Some(value) = f() {
            return value;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(POLL);
    }
}

/// A key event the owner saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    press: bool,
    keycode: u8,
    state: u16,
}

/// A private Xvfb with an owner window that has the focus, and an injector.
struct Desk {
    xvfb: Xvfb,
    owner: RustConnection,
    /// The owner's window: the one the tap watches.
    window: Window,
    /// Another window of the owner's, without key events: where the focus goes away to.
    other: Window,
    injector: RustConnection,
}

impl Desk {
    fn start() -> Self {
        Self::with_layout(None)
    }

    /// A desk whose keymap has `layout` (`setxkbmap -layout`) before any client connects.
    fn with_layout(layout: Option<&str>) -> Self {
        let xvfb = Xvfb::start();
        if let Some(layout) = layout {
            run("setxkbmap", &["-display", &xvfb.display, "-layout", layout]);
        }
        let (owner, screen) =
            RustConnection::connect(Some(&xvfb.display)).expect("the owner connects");
        let root = owner.setup().roots[screen].root;
        // As winit: XKB, with detectable autorepeat, and XInput 2.
        let xkb = owner
            .xkb_use_extension(1, 0)
            .expect("UseExtension")
            .reply()
            .expect("UseExtension's reply");
        assert!(xkb.supported, "Xvfb has XKB 1.0");
        owner
            .xkb_per_client_flags(
                xkb::ID::USE_CORE_KBD.into(),
                PerClientFlag::DETECTABLE_AUTO_REPEAT,
                PerClientFlag::DETECTABLE_AUTO_REPEAT,
                0u32.into(),
                0u32.into(),
                0u32.into(),
            )
            .expect("PerClientFlags")
            .reply()
            .expect("PerClientFlags' reply");
        owner
            .xinput_xi_query_version(2, 2)
            .expect("XIQueryVersion")
            .reply()
            .expect("XIQueryVersion's reply");
        let window = owner.generate_id().expect("an id");
        let other = owner.generate_id().expect("an id");
        for (id, x, mask) in [(window, 0, winit_mask()), (other, 200, EventMask::NO_EVENT)] {
            owner
                .create_window(
                    x11rb::COPY_DEPTH_FROM_PARENT,
                    id,
                    root,
                    x,
                    0,
                    100,
                    100,
                    0,
                    WindowClass::INPUT_OUTPUT,
                    x11rb::COPY_FROM_PARENT,
                    &CreateWindowAux::new().event_mask(mask),
                )
                .expect("CreateWindow");
        }
        owner
            .xinput_xi_select_events(
                window,
                &[xinput::EventMask {
                    deviceid: xinput::Device::ALL_MASTER.into(),
                    mask: vec![winit_xi_mask()],
                }],
            )
            .expect("XISelectEvents");
        owner.map_window(window).expect("MapWindow");
        owner.map_window(other).expect("MapWindow");
        owner.flush().expect("flush");
        until("the owner's window to map", WAIT, || {
            match owner.poll_for_event().expect("the owner's events") {
                Some(Event::MapNotify(e)) if e.window == window => Some(()),
                _ => None,
            }
        });
        let (injector, _) =
            RustConnection::connect(Some(&xvfb.display)).expect("the injector connects");
        // Its XKB requests (a group lock) need it too.
        injector
            .xkb_use_extension(1, 0)
            .expect("UseExtension")
            .reply()
            .expect("UseExtension's reply");
        let desk = Self {
            xvfb,
            owner,
            window,
            other,
            injector,
        };
        desk.focus(window);
        // The first key from the XTEST keyboard brings its keymap into the core keyboard, with a
        // `NewKeyboardNotify`: typed now, before any tap connects, so no tap reads a keymap for it.
        desk.tap_key(desk.keycode(SHIFT_L));
        desk
    }

    /// Gives `window` the input focus.
    fn focus(&self, window: Window) {
        self.owner
            .set_input_focus(InputFocus::NONE, window, x11rb::CURRENT_TIME)
            .expect("SetInputFocus");
        self.owner.sync().expect("sync");
    }

    /// Stops autorepeat on the server, so a key held across a few steps sends one press.
    fn no_autorepeat(&self) {
        self.injector
            .change_keyboard_control(
                &ChangeKeyboardControlAux::new().auto_repeat_mode(AutoRepeatMode::OFF),
            )
            .expect("ChangeKeyboardControl");
        self.injector.sync().expect("sync");
    }

    /// The first keycode with `keysym` at any level.
    fn keycode(&self, keysym: u32) -> u8 {
        let setup = self.owner.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = self
            .owner
            .get_keyboard_mapping(min, max - min + 1)
            .expect("GetKeyboardMapping")
            .reply()
            .expect("GetKeyboardMapping's reply");
        let per = usize::from(map.keysyms_per_keycode);
        let at = map
            .keysyms
            .chunks(per)
            .position(|syms| syms.contains(&keysym))
            .unwrap_or_else(|| panic!("no keycode has keysym {keysym:#x}"));
        min + u8::try_from(at).expect("a keycode")
    }

    /// Injects a press (`down`) or release of `keycode`, without waiting.
    fn inject(&self, keycode: u8, down: bool) {
        let kind = if down {
            KEY_PRESS_EVENT
        } else {
            KEY_RELEASE_EVENT
        };
        self.injector
            .xtest_fake_input(kind, keycode, x11rb::CURRENT_TIME, x11rb::NONE, 0, 0, 0)
            .expect("FakeInput");
        self.injector.flush().expect("flush");
    }

    /// Injects a press or release of `keycode` and waits for the owner to see it.
    fn key(&self, keycode: u8, down: bool) -> Seen {
        self.inject(keycode, down);
        let seen = self.owner_key();
        assert_eq!(
            (seen.keycode, seen.press),
            (keycode, down),
            "the owner saw another key"
        );
        seen
    }

    /// A press and release of `keycode`, each seen by the owner.
    fn tap_key(&self, keycode: u8) {
        self.key(keycode, true);
        self.key(keycode, false);
    }

    /// The next key event the owner gets, waited for.
    fn owner_key(&self) -> Seen {
        until("the owner's next key event", WAIT, || {
            match self.owner.poll_for_event().expect("the owner's events") {
                Some(Event::KeyPress(e)) => Some(Seen {
                    press: true,
                    keycode: e.detail,
                    state: e.state.into(),
                }),
                Some(Event::KeyRelease(e)) => Some(Seen {
                    press: false,
                    keycode: e.detail,
                    state: e.state.into(),
                }),
                _ => None,
            }
        })
    }

    /// A tap on the owner's window, pumped until it is ready (its connection and keymap there).
    fn tap(&self) -> X11KeyTap {
        let target = Target::parse(Some(&self.xvfb.display)).expect("the display parses");
        let mut tap = X11KeyTap::new(target, self.window);
        until("the tap to be ready", WAIT, || {
            tap.pump(Instant::now());
            tap.mods_now().map(drop)
        });
        tap
    }
}

/// Pumps `tap` and gathers its records until `done` says they are all there.
fn records(tap: &mut X11KeyTap, what: &str, done: impl Fn(&[KeyRecord]) -> bool) -> Vec<KeyRecord> {
    let mut got = Vec::new();
    let end = Instant::now() + WAIT;
    loop {
        tap.pump(Instant::now());
        tap.drain(&mut got);
        if done(&got) {
            return got;
        }
        assert!(
            Instant::now() < end,
            "timed out waiting for {what}: {got:?}"
        );
        thread::sleep(POLL);
    }
}

/// The records' keys and actions.
fn named(records: &[KeyRecord]) -> Vec<(RecordedKey, KeyAction)> {
    records.iter().map(|r| (r.key, r.action)).collect()
}

fn kp(key: KeypadKey) -> RecordedKey {
    RecordedKey::Keypad(key)
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn the_toolkit_still_gets_every_key() {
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
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn an_autorepeat_is_one_press() {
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
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn num_lock_super_and_shift_reach_the_records() {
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
}

#[test]
#[ignore = "needs Xvfb, setxkbmap and XTEST"]
fn a_new_keymap_is_read() {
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
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn a_changed_key_mapping_is_read() {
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
}

#[test]
#[ignore = "needs Xvfb, setxkbmap and XTEST"]
fn a_group_switch_needs_no_read() {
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
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn focus_away_with_a_key_held() {
    let desk = Desk::start();
    desk.no_autorepeat();
    let kp4 = desk.keycode(KP_LEFT);
    let mut tap = desk.tap();
    desk.key(kp4, true);
    desk.focus(desk.other);
    // Its release goes to the other window: the owner sees none.
    desk.inject(kp4, false);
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
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn a_dead_server_turns_the_tap_off() {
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
}

#[test]
#[ignore = "needs Xvfb and XTEST"]
fn a_settled_pump_on_a_live_connection_allocates_nothing() {
    let desk = Desk::start();
    let mut tap = desk.tap();
    let now = Instant::now();
    for _ in 0..3 {
        tap.pump(now);
    }
    let ((), n) = allocations(|| tap.pump(now));
    assert_eq!(n, 0, "allocations in a settled pump");
}
