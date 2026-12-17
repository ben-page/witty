//! The eight real modifiers ([`RealMods`]) and the map from them to the reported ones ([`ModMap`]): which real
//! modifiers Alt, Super, Hyper, Meta and Num Lock are in one keymap. A tap finds those in its keymap (libxkbcommon
//! on Wayland, XKB's virtual modifiers on X11) and builds the map here, so both report modifiers by the same rules.

use super::KeyMods;

/// A set of the eight real modifiers, one bit each in X11's order (Shift, Lock, Control, Mod1 to Mod5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct RealMods(u8);

impl RealMods {
    pub(crate) const EMPTY: Self = Self(0);
    pub(crate) const SHIFT: Self = Self(1);
    pub(crate) const LOCK: Self = Self(1 << 1);
    pub(crate) const CONTROL: Self = Self(1 << 2);
    #[cfg(test)]
    pub(crate) const MOD1: Self = Self(1 << 3);
    #[cfg(test)]
    pub(crate) const MOD2: Self = Self(1 << 4);
    #[cfg(test)]
    pub(crate) const MOD3: Self = Self(1 << 5);
    #[cfg(test)]
    pub(crate) const MOD4: Self = Self(1 << 6);
    #[cfg(test)]
    pub(crate) const MOD5: Self = Self(1 << 7);

    /// The set whose bits are `bits`, in X11's order (an X11 event's modifier mask, low byte).
    pub(crate) const fn from_bits(bits: u8) -> Self {
        Self(bits)
    }

    /// Whether `self` and `other` share a modifier.
    pub(crate) const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// The modifiers in `self` that are not in `other`.
    pub(crate) const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

/// The real modifiers each reported modifier maps to in one keymap, found once per keymap. Shift, Lock (Caps Lock)
/// and Control are their own real modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ModMap {
    alt: RealMods,
    super_: RealMods,
    /// Hyper's real modifiers that Super does not use: Hyper sharing Super's modifier is not reported (else every
    /// Super chord would also be Hyper).
    hyper: RealMods,
    /// Meta's real modifiers that Alt does not use, by the same rule.
    meta: RealMods,
    num_lock: RealMods,
}

impl ModMap {
    /// The map of a keymap whose Alt, Super, Hyper, Meta and Num Lock are these real modifiers (empty for one the
    /// keymap lacks or maps to no real modifier: it is never reported).
    pub(crate) const fn new(
        alt: RealMods,
        super_: RealMods,
        hyper: RealMods,
        meta: RealMods,
        num_lock: RealMods,
    ) -> Self {
        Self {
            alt,
            super_,
            hyper: hyper.without(super_),
            meta: meta.without(alt),
            num_lock,
        }
    }

    /// The reported modifiers for the real modifiers `active`.
    pub(crate) fn key_mods(self, active: RealMods) -> KeyMods {
        [
            (RealMods::SHIFT, KeyMods::SHIFT),
            (self.alt, KeyMods::ALT),
            (RealMods::CONTROL, KeyMods::CTRL),
            (self.super_, KeyMods::SUPER),
            (self.hyper, KeyMods::HYPER),
            (self.meta, KeyMods::META),
            (RealMods::LOCK, KeyMods::CAPS_LOCK),
            (self.num_lock, KeyMods::NUM_LOCK),
        ]
        .into_iter()
        .filter(|&(real, _)| active.intersects(real))
        .fold(KeyMods::EMPTY, |mods, (_, bit)| mods.union(bit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The usual desktop map: Alt and Meta on Mod1, Num Lock on Mod2, Super and Hyper on Mod4.
    const SHARED: ModMap = ModMap::new(
        RealMods::MOD1,
        RealMods::MOD4,
        RealMods::MOD4,
        RealMods::MOD1,
        RealMods::MOD2,
    );

    /// Hyper and Meta on modifiers of their own (Mod3, Mod5).
    const OWN: ModMap = ModMap::new(
        RealMods::MOD1,
        RealMods::MOD4,
        RealMods::MOD3,
        RealMods::MOD5,
        RealMods::MOD2,
    );

    #[test]
    fn shift_lock_and_control_are_their_own_modifiers() {
        assert_eq!(SHARED.key_mods(RealMods::SHIFT), KeyMods::SHIFT);
        assert_eq!(SHARED.key_mods(RealMods::LOCK), KeyMods::CAPS_LOCK);
        assert_eq!(SHARED.key_mods(RealMods::CONTROL), KeyMods::CTRL);
        assert_eq!(SHARED.key_mods(RealMods::EMPTY), KeyMods::EMPTY);
        assert_eq!(
            SHARED.key_mods(RealMods::from_bits(0b111)),
            KeyMods::SHIFT
                .union(KeyMods::CAPS_LOCK)
                .union(KeyMods::CTRL),
            "by their bits"
        );
    }

    #[test]
    fn hyper_sharing_supers_modifier_is_not_reported() {
        assert_eq!(SHARED.key_mods(RealMods::MOD4), KeyMods::SUPER);
        assert_eq!(OWN.key_mods(RealMods::MOD4), KeyMods::SUPER);
        assert_eq!(OWN.key_mods(RealMods::MOD3), KeyMods::HYPER, "on its own");
    }

    #[test]
    fn meta_sharing_alts_modifier_is_not_reported() {
        assert_eq!(SHARED.key_mods(RealMods::MOD1), KeyMods::ALT);
        assert_eq!(OWN.key_mods(RealMods::MOD5), KeyMods::META, "on its own");
    }

    #[test]
    fn num_lock_is_its_modifier() {
        assert_eq!(SHARED.key_mods(RealMods::MOD2), KeyMods::NUM_LOCK);
        assert_eq!(
            SHARED.key_mods(RealMods::from_bits(0b1_0001)),
            KeyMods::NUM_LOCK.union(KeyMods::SHIFT),
            "Mod2 with Shift"
        );
    }

    #[test]
    fn a_modifier_with_no_real_one_is_never_reported() {
        let none = ModMap::new(
            RealMods::MOD1,
            RealMods::EMPTY,
            RealMods::EMPTY,
            RealMods::EMPTY,
            RealMods::EMPTY,
        );
        assert_eq!(
            none.key_mods(RealMods::from_bits(0xff)),
            KeyMods::SHIFT
                .union(KeyMods::ALT)
                .union(KeyMods::CTRL)
                .union(KeyMods::CAPS_LOCK),
            "every real modifier on"
        );
    }
}
