//! The X11 key tap's test desk: a private Xvfb ([`Xvfb`]), an "owner" client that plays the toolkit (winit's core
//! event mask on its window, XKB's detectable autorepeat and winit's `XInput` 2 events, focus among them), and an
//! injector that types with XTEST. An XTEST request is answered before its event is delivered, so each key waits,
//! bounded, for the owner to see its event. [`limited`] runs a test with a time limit, so one whose call blocks
//! fails instead of hanging the run.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{self, ConnectionExt as _, XIEventMask};
use x11rb::protocol::xkb::{self, ConnectionExt as _, PerClientFlag};
use x11rb::protocol::xproto::{
    AutoRepeatMode, ChangeKeyboardControlAux, ConnectionExt as _, CreateWindowAux, EventMask,
    InputFocus, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::*;
use crate::keys::{KeypadKey, RecordedKey};
use crate::x11::xvfb::{Xvfb, run};

/// How long one Xvfb test may take in all, every step together.
const LIMIT: Duration = Duration::from_secs(60);

/// Runs `test` on a thread of its own and waits for it at most [`LIMIT`]: a panic in it fails the test as its own,
/// and a test still running at the limit fails, naming the limit (its thread and Xvfb end with the test process).
pub(super) fn limited(test: impl FnOnce() + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    let runner = thread::spawn(move || {
        test();
        let _ = tx.send(());
    });
    match rx.recv_timeout(LIMIT) {
        Ok(()) | Err(RecvTimeoutError::Disconnected) => {
            if let Err(panic) = runner.join() {
                std::panic::resume_unwind(panic);
            }
        }
        Err(RecvTimeoutError::Timeout) => {
            panic!("the test did not end within {LIMIT:?}: a call blocked")
        }
    }
}

/// How long one step may take: a key reaching the owner, the tap getting ready, a new keymap read.
pub(super) const WAIT: Duration = Duration::from_secs(10);
/// How often a bounded wait looks again.
pub(super) const POLL: Duration = Duration::from_millis(2);

// Keysyms.
pub(super) const NUM_LOCK: u32 = 0xff7f;
pub(super) const SHIFT_L: u32 = 0xffe1;
pub(super) const SUPER_L: u32 = 0xffeb;
/// Keypad 4's first level.
pub(super) const KP_LEFT: u32 = 0xff96;
/// Keypad 4's second level.
pub(super) const KP_4: u32 = 0xffb4;
/// Keypad 5's first level.
pub(super) const KP_BEGIN: u32 = 0xff9d;
pub(super) const FIVE: u32 = 0x35;
pub(super) const LETTER_A: u32 = 0x61;

/// The core event mask winit gives its windows.
pub(super) fn winit_mask() -> EventMask {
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
pub(super) fn winit_xi_mask() -> XIEventMask {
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
pub(super) fn until<T>(what: &str, within: Duration, mut f: impl FnMut() -> Option<T>) -> T {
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
pub(super) struct Seen {
    pub(super) press: bool,
    pub(super) keycode: u8,
    pub(super) state: u16,
}

/// A private Xvfb with an owner window that has the focus, and an injector.
pub(super) struct Desk {
    pub(super) xvfb: Xvfb,
    pub(super) owner: RustConnection,
    /// The owner's window: the one the tap watches.
    pub(super) window: Window,
    /// Another window of the owner's, with key events: where the focus goes away to.
    pub(super) other: Window,
    pub(super) injector: RustConnection,
}

impl Desk {
    pub(super) fn start() -> Self {
        Self::with_layout(None)
    }

    /// A desk whose keymap has `layout` (`setxkbmap -layout`) before any client connects.
    pub(super) fn with_layout(layout: Option<&str>) -> Self {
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
        for (id, x, mask) in [
            (window, 0, winit_mask()),
            (other, 200, EventMask::KEY_PRESS | EventMask::KEY_RELEASE),
        ] {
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
    pub(super) fn focus(&self, window: Window) {
        self.owner
            .set_input_focus(InputFocus::NONE, window, x11rb::CURRENT_TIME)
            .expect("SetInputFocus");
        self.owner.sync().expect("sync");
    }

    /// Stops autorepeat on the server, so a key held across a few steps sends one press.
    pub(super) fn no_autorepeat(&self) {
        self.injector
            .change_keyboard_control(
                &ChangeKeyboardControlAux::new().auto_repeat_mode(AutoRepeatMode::OFF),
            )
            .expect("ChangeKeyboardControl");
        self.injector.sync().expect("sync");
    }

    /// The first keycode with `keysym` at any level.
    pub(super) fn keycode(&self, keysym: u32) -> u8 {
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
    pub(super) fn key(&self, keycode: u8, down: bool) -> Seen {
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
    pub(super) fn tap_key(&self, keycode: u8) {
        self.key(keycode, true);
        self.key(keycode, false);
    }

    /// The next key event the owner gets, waited for.
    pub(super) fn owner_key(&self) -> Seen {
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
    pub(super) fn tap(&self) -> X11KeyTap {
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
pub(super) fn records(
    tap: &mut X11KeyTap,
    what: &str,
    done: impl Fn(&[KeyRecord]) -> bool,
) -> Vec<KeyRecord> {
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
pub(super) fn named(records: &[KeyRecord]) -> Vec<(RecordedKey, KeyAction)> {
    records.iter().map(|r| (r.key, r.action)).collect()
}

pub(super) fn kp(key: KeypadKey) -> RecordedKey {
    RecordedKey::Keypad(key)
}
