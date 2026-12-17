//! The tap on events and a keymap built by hand, with no server. `records` holds the naming and record rules and the
//! contract suite; `schedule` the keymap reads, the losses and the helper's outcomes; `hung` the tap against fake
//! servers that never answer, where no call on the window's thread may wait.

mod hung;
mod records;
mod schedule;

use std::time::Instant;

use x11rb::protocol::Event;
use x11rb::protocol::xkb::{
    GetMapMap, GetMapReply, KTMapEntry, KeySymMap, KeyType, MapNotifyEvent, NewKeyboardNotifyEvent,
    StateNotifyEvent,
};
use x11rb::protocol::xproto::{FocusInEvent, KeyPressEvent, ModMask};

use super::*;
use crate::keys::{KeypadKey, RecordedKey};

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

fn rec(key: RecordedKey, action: KeyAction, keycode: u8, mods: KeyMods) -> KeyRecord {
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
