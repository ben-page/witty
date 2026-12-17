//! The resolver on replies built by hand; `mods` holds the modifier tests.

use x11rb::protocol::xkb::{GetMapMap, GetMapReply, KTMapEntry, KeySymMap, KeyType};
use x11rb::protocol::xproto::ModMask;

use super::*;

mod mods;

// Real modifier bits, as a core event's state carries them.
const SHIFT: u16 = 1;
const LOCK: u16 = 1 << 1;
const CONTROL: u16 = 1 << 2;
const MOD1: u16 = 1 << 3;
const MOD2: u16 = 1 << 4;
const MOD3: u16 = 1 << 5;
const MOD4: u16 = 1 << 6;

const KP_LEFT: u32 = 0xff96;
const KP_4: u32 = 0xffb4;
const A: u32 = 0x61;
const B: u32 = 0x62;
const C: u32 = 0x63;

/// The type indices of [`types`], as the server numbers them.
const ONE_LEVEL: u8 = 0;
const KEYPAD: u8 = 1;

/// The first keycode of [`reply`]'s keys.
const FIRST_KEY: u8 = 80;
/// Keypad 4 (evdev 75).
const KEYPAD_4: u8 = 83;

/// A core event state with real modifiers `mods` and group `group`.
fn state(mods: u16, group: u16) -> u16 {
    mods | group << 13
}

fn entry(mods: u16, level: u8, active: bool) -> KTMapEntry {
    KTMapEntry {
        active,
        mods_mask: ModMask::from(mods),
        level,
        mods_mods: ModMask::from(mods),
        mods_vmods: 0u16.into(),
    }
}

fn key_type(mods: u16, levels: u8, map: Vec<KTMapEntry>) -> KeyType {
    KeyType {
        mods_mask: ModMask::from(mods),
        mods_mods: ModMask::from(mods),
        num_levels: levels,
        map,
        ..KeyType::default()
    }
}

/// `ONE_LEVEL`, and `KEYPAD` as XKB's `KEYPAD` type with Num Lock on Mod2: Num Lock gives level 2, Shift with it
/// level 1. An inactive entry (its virtual modifier maps to nothing) gives Shift alone level 2; it must not count.
fn types() -> Vec<KeyType> {
    vec![
        key_type(0, 1, vec![]),
        key_type(
            SHIFT | MOD2,
            2,
            vec![entry(MOD2, 1, true), entry(SHIFT, 1, false)],
        ),
    ]
}

fn key(types: [u8; 4], group_info: u8, width: u8, syms: Vec<u32>) -> KeySymMap {
    KeySymMap {
        kt_index: types,
        group_info,
        width,
        syms,
    }
}

/// A reply holding `keys` from keycode [`FIRST_KEY`], the types from index `first_type`, and the virtual modifiers
/// `present` (a mask) mapped to `real`, one mask per bit.
fn reply(
    first_type: u8,
    types: Vec<KeyType>,
    keys: Vec<KeySymMap>,
    present: u16,
    real: Vec<ModMask>,
) -> GetMapReply {
    let n_types = u8::try_from(types.len()).expect("a test has few types");
    let n_keys = u8::try_from(keys.len()).expect("a test has few keys");
    GetMapReply {
        device_id: 3,
        sequence: 1,
        length: 0,
        min_key_code: 8,
        max_key_code: 255,
        first_type,
        n_types,
        total_types: n_types,
        first_key_sym: FIRST_KEY,
        total_syms: 0,
        n_key_syms: n_keys,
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
        virtual_mods: present.into(),
        map: GetMapMap {
            types_rtrn: Some(types),
            syms_rtrn: Some(keys),
            vmods_rtrn: Some(real),
            ..GetMapMap::default()
        },
    }
}

/// Keycodes 80 to 82 have no symbols, 83 is keypad 4.
fn keypad_keys() -> Vec<KeySymMap> {
    let mut keys: Vec<_> = (0..3).map(|_| key([0; 4], 0, 0, vec![])).collect();
    keys.push(key([KEYPAD; 4], 1, 2, vec![KP_LEFT, KP_4]));
    keys
}

fn keypad_map() -> XkbMap {
    XkbMap::new(&reply(0, types(), keypad_keys(), 0, vec![]), [None; 5]).expect("a usable map")
}

/// A map whose only key, at [`FIRST_KEY`], has one symbol per group (`A`, `B`, `C`…) and `group_info`.
fn groups_map(group_info: u8, syms: Vec<u32>) -> XkbMap {
    let width = 1;
    let keys = vec![key([ONE_LEVEL; 4], group_info, width, syms)];
    XkbMap::new(&reply(0, types(), keys, 0, vec![]), [None; 5]).expect("a usable map")
}

#[test]
fn keypad_four_is_kp4_with_num_lock_and_kp_left_without() {
    let map = keypad_map();
    assert_eq!(map.keysym(KEYPAD_4, state(MOD2, 0)), KP_4, "Num Lock");
    assert_eq!(map.keysym(KEYPAD_4, state(0, 0)), KP_LEFT, "no Num Lock");
}

#[test]
fn shift_with_num_lock_is_kp_left() {
    let map = keypad_map();
    assert_eq!(map.keysym(KEYPAD_4, state(SHIFT | MOD2, 0)), KP_LEFT);
    assert_eq!(
        map.keysym(KEYPAD_4, state(SHIFT, 0)),
        KP_LEFT,
        "Shift alone: its entry is inactive"
    );
}

#[test]
fn modifiers_the_type_does_not_use_are_ignored() {
    let map = keypad_map();
    for other in [LOCK, CONTROL, MOD1, MOD3, MOD4, LOCK | CONTROL | MOD4] {
        assert_eq!(
            map.keysym(KEYPAD_4, state(MOD2 | other, 0)),
            KP_4,
            "Num Lock with {other:#x}"
        );
        assert_eq!(
            map.keysym(KEYPAD_4, state(other, 0)),
            KP_LEFT,
            "{other:#x} alone"
        );
    }
}

#[test]
fn a_group_past_the_keys_own_goes_by_its_rule() {
    // (group_info, the symbols, the group asked, the symbol expected, what)
    let cases = [
        (3, vec![A, B, C], 2, C, "in range"),
        (3, vec![A, B, C], 3, A, "wrapped"),
        (2, vec![A, B], 2, A, "wrapped"),
        (2, vec![A, B], 3, B, "wrapped"),
        (0x40 | 3, vec![A, B, C], 3, C, "clamped"),
        (0x40 | 2, vec![A, B], 2, B, "clamped"),
        (0x80 | 1 << 4 | 3, vec![A, B, C], 3, B, "redirected to 1"),
        (0x80 | 1 << 4 | 2, vec![A, B], 2, B, "redirected to 1"),
        (
            0x80 | 3 << 4 | 2,
            vec![A, B],
            3,
            A,
            "redirected to 3, out of range: 0",
        ),
        (
            0x80 | 2 << 4 | 2,
            vec![A, B],
            2,
            A,
            "redirected to 2, out of range: 0",
        ),
        (
            0xc0 | 1 << 4 | 3,
            vec![A, B, C],
            3,
            A,
            "both flags: wrapped, as the server does",
        ),
        (1, vec![A], 3, A, "one group"),
    ];
    for (group_info, syms, group, want, what) in cases {
        let map = groups_map(group_info, syms);
        assert_eq!(
            map.keysym(FIRST_KEY, state(0, group)),
            want,
            "group_info {group_info:#x}, group {group}: {what}"
        );
    }
}

#[test]
fn whatever_the_reply_lacks_is_no_symbol() {
    let truncated = vec![key([KEYPAD; 4], 1, 2, vec![KP_LEFT])];
    let map = XkbMap::new(&reply(0, types(), truncated, 0, vec![]), [None; 5]).expect("map");
    assert_eq!(
        map.keysym(FIRST_KEY, state(0, 0)),
        KP_LEFT,
        "the symbol it has"
    );
    assert_eq!(
        map.keysym(FIRST_KEY, state(MOD2, 0)),
        NO_SYMBOL,
        "a truncated list"
    );

    let past_types = vec![key([2, 200, 255, 0], 3, 2, vec![A, B, C, A, B, C])];
    let map = XkbMap::new(&reply(0, types(), past_types, 0, vec![]), [None; 5]).expect("map");
    for group in 0..3 {
        assert_eq!(
            map.keysym(FIRST_KEY, state(0, group)),
            NO_SYMBOL,
            "a type index past the types, group {group}"
        );
    }

    // The types from index 1: type 0 is before them.
    let keys = vec![
        key([0; 4], 1, 1, vec![A]),
        key([1; 4], 1, 2, vec![KP_LEFT, KP_4]),
    ];
    let later = types().split_off(1);
    let map = XkbMap::new(&reply(1, later, keys, 0, vec![]), [None; 5]).expect("map");
    assert_eq!(
        map.keysym(FIRST_KEY, 0),
        NO_SYMBOL,
        "a type before the first"
    );
    assert_eq!(
        map.keysym(FIRST_KEY + 1, state(MOD2, 0)),
        KP_4,
        "the type list starts at first_type"
    );

    let map = keypad_map();
    for keycode in [0, 8, FIRST_KEY - 1, FIRST_KEY, KEYPAD_4 + 1, 255] {
        assert_eq!(
            map.keysym(keycode, state(MOD2, 0)),
            NO_SYMBOL,
            "keycode {keycode}: no key or no group"
        );
    }

    let narrow = vec![key([KEYPAD; 4], 1, 1, vec![KP_LEFT, KP_4])];
    let map = XkbMap::new(&reply(0, types(), narrow, 0, vec![]), [None; 5]).expect("map");
    assert_eq!(
        map.keysym(FIRST_KEY, state(MOD2, 0)),
        NO_SYMBOL,
        "a level past the key's width"
    );

    let huge = vec![key([ONE_LEVEL; 4], 0x0f, 255, vec![A])];
    let map = XkbMap::new(&reply(0, types(), huge, 0, vec![]), [None; 5]).expect("map");
    assert_eq!(
        map.keysym(FIRST_KEY, state(0xff, 3)),
        NO_SYMBOL,
        "15 groups of 255"
    );
}

#[test]
fn a_reply_without_a_part_is_refused() {
    let mut no_types = reply(0, types(), keypad_keys(), 0, vec![]);
    no_types.map.types_rtrn = None;
    assert_eq!(
        XkbMap::new(&no_types, [None; 5]).err(),
        Some(XkbMapError::Missing("key types"))
    );
    let mut no_syms = reply(0, types(), keypad_keys(), 0, vec![]);
    no_syms.map.syms_rtrn = None;
    assert_eq!(
        XkbMap::new(&no_syms, [None; 5]).err(),
        Some(XkbMapError::Missing("key symbols"))
    );
    let mut no_vmods = reply(0, types(), keypad_keys(), 0, vec![]);
    no_vmods.map.vmods_rtrn = None;
    assert_eq!(
        XkbMap::new(&no_vmods, [None; 5]).err(),
        Some(XkbMapError::Missing("virtual modifiers"))
    );
}

#[test]
fn the_request_asks_for_what_the_map_is_made_of() {
    // Nothing more: every other part would only make the reply longer.
    assert_eq!(
        u16::from(map_parts()),
        u16::from(MapPart::KEY_TYPES)
            | u16::from(MapPart::KEY_SYMS)
            | u16::from(MapPart::VIRTUAL_MODS)
    );
    // `XkbMap::new` takes the indices in this order.
    assert_eq!(
        VIRTUAL_MOD_NAMES,
        ["Alt", "Super", "Hyper", "Meta", "NumLock"]
    );
}

#[test]
fn the_map_crosses_threads() {
    fn is_send<T: Send>() {}
    is_send::<XkbMap>();
}
