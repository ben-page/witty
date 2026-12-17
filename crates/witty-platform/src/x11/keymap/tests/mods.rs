//! The reported modifiers of replies built by hand, and the virtual modifiers' indices from their names.

use super::*;

/// The usual desktop's virtual modifiers, at made-up indices: `NumLock` 0 (Mod2), `Alt` 1 and `Meta` 3 (Mod1),
/// `Super` 4 and `Hyper` 5 (Mod4), and `LevelThree` 2 (Mod5), which the map does not report.
fn desktop_map() -> XkbMap {
    let present = 0b11_1111;
    let real = [MOD2, MOD1, 1 << 7, MOD1, MOD4, MOD4]
        .map(ModMask::from)
        .to_vec();
    let vmods = [Some(1), Some(4), Some(5), Some(3), Some(0)];
    XkbMap::new(&reply(0, types(), keypad_keys(), present, real), vmods).expect("map")
}

fn mods(map: &XkbMap, real: u16) -> KeyMods {
    map.mods(u8::try_from(real).expect("a real modifier mask"))
}

#[test]
fn the_virtual_modifiers_report_their_real_ones() {
    let map = desktop_map();
    assert_eq!(
        mods(&map, MOD1),
        KeyMods::ALT,
        "Meta shares Alt's: not reported"
    );
    assert_eq!(mods(&map, MOD2), KeyMods::NUM_LOCK);
    assert_eq!(
        mods(&map, MOD4),
        KeyMods::SUPER,
        "Hyper shares Super's: not reported"
    );
    assert_eq!(mods(&map, 1 << 7), KeyMods::EMPTY, "LevelThree");
    assert_eq!(
        mods(&map, SHIFT | LOCK | CONTROL),
        KeyMods::SHIFT
            .union(KeyMods::CAPS_LOCK)
            .union(KeyMods::CTRL)
    );
}

#[test]
fn hyper_and_meta_on_their_own_modifiers_are_reported() {
    let present = 0b1_1111;
    let real = [MOD1, MOD4, MOD3, 1 << 7, MOD2].map(ModMask::from).to_vec();
    let vmods = [Some(0), Some(1), Some(2), Some(3), Some(4)];
    let map = XkbMap::new(&reply(0, types(), keypad_keys(), present, real), vmods).expect("map");
    assert_eq!(mods(&map, MOD3), KeyMods::HYPER);
    assert_eq!(mods(&map, 1 << 7), KeyMods::META);
    assert_eq!(
        mods(&map, MOD4 | MOD3),
        KeyMods::SUPER.union(KeyMods::HYPER)
    );
}

#[test]
fn a_virtual_modifier_with_no_real_one_is_never_active() {
    // Bits 0, 3 and 7 present: Alt (0) on Mod1, Meta (3) on nothing, Num Lock (7) on Mod2. Super is at 9, which the
    // reply does not hold; Hyper's index is past the sixteen.
    let present = 1 | 1 << 3 | 1 << 7;
    let real = [MOD1, 0, MOD2].map(ModMask::from).to_vec();
    let vmods = [Some(0), Some(9), Some(200), Some(3), Some(7)];
    let map = XkbMap::new(&reply(0, types(), keypad_keys(), present, real), vmods).expect("map");
    assert_eq!(
        mods(&map, 0xff),
        KeyMods::SHIFT
            .union(KeyMods::CAPS_LOCK)
            .union(KeyMods::CTRL)
            .union(KeyMods::ALT)
            .union(KeyMods::NUM_LOCK),
        "every real modifier on"
    );

    // A reply whose mask claims more virtual modifiers than it has masks. x11rb's parser reads exactly one mask per bit,
    // so it cannot hand over such a reply: the check is defence in depth.
    let short = XkbMap::new(
        &reply(0, types(), keypad_keys(), 0b11, vec![ModMask::from(MOD1)]),
        [Some(1), None, None, None, Some(0)],
    )
    .expect("map");
    assert!(!mods(&short, 0xff).contains(KeyMods::ALT), "no mask for it");
    assert!(
        mods(&short, MOD1).contains(KeyMods::NUM_LOCK),
        "the first mask"
    );
}

#[test]
fn virtual_modifier_names_give_their_indices() {
    const ALT: Atom = 100;
    const SUPER: Atom = 101;
    const META: Atom = 103;
    const NUM_LOCK: Atom = 104;
    const OTHER: Atom = 105;
    let wanted = [ALT, SUPER, 0, META, NUM_LOCK];
    // Bits 0, 1, 4, 5, 12: NumLock, Alt, an unnamed one (atom 0), Super, another.
    let names = [NUM_LOCK, ALT, 0, SUPER, OTHER];
    assert_eq!(
        virtual_mod_indices(1 | 1 << 1 | 1 << 4 | 1 << 5 | 1 << 12, &names, wanted),
        [Some(1), Some(5), None, None, Some(0)]
    );
    assert_eq!(
        virtual_mod_indices(0xffff, &names, wanted),
        [Some(1), Some(3), None, None, Some(0)],
        "fewer names than bits"
    );
    assert_eq!(virtual_mod_indices(0, &names, wanted), [None; 5], "no bits");
}

#[test]
fn each_named_virtual_modifier_reports_its_own_bit() {
    // The atoms a server gave the names, and the virtual modifiers at indices 2, 5, 6, 9, 11 and 14 in a made-up
    // order: each reported one on a real modifier of its own, `LevelThree` on none.
    let atom = |name: &str| -> Atom {
        match name {
            "Alt" => 31,
            "Super" => 32,
            "Hyper" => 33,
            "Meta" => 34,
            "NumLock" => 35,
            _ => 36,
        }
    };
    let present: u16 = 1 << 2 | 1 << 5 | 1 << 6 | 1 << 9 | 1 << 11 | 1 << 14;
    let names = ["Meta", "NumLock", "LevelThree", "Hyper", "Alt", "Super"].map(atom);
    let real = [1 << 7, MOD2, 0, MOD3, MOD1, MOD4]
        .map(ModMask::from)
        .to_vec();
    let vmods = virtual_mod_indices(present, &names, VIRTUAL_MOD_NAMES.map(atom));
    let map = XkbMap::new(&reply(0, types(), keypad_keys(), present, real), vmods).expect("map");
    for (real, want) in [
        (MOD1, KeyMods::ALT),
        (MOD4, KeyMods::SUPER),
        (MOD3, KeyMods::HYPER),
        (1 << 7, KeyMods::META),
        (MOD2, KeyMods::NUM_LOCK),
    ] {
        assert_eq!(mods(&map, real), want, "{real:#x}");
    }
}
