//! XKB's keymap as the X server holds it ([`XkbMap`]): the key types, each key's symbols and the virtual
//! modifiers' real ones, as XKB's `GetMap` returns them, resolved in Rust with no library and no keymap compile.
//! [`XkbMap::keysym`] gives the keysym of a core key event (its keycode and state), [`XkbMap::mods`] the reported
//! modifiers of a set of real modifiers.
//!
//! The reply is the server's, and its numbers are untrusted: a count, index or width that points past what the reply
//! holds gives no symbol (or no modifier), never a panic or a wrapped number.
//!
//! Measured 2026-12-15 on Xvfb: `GetMap` and `GetNames` together take 48 µs and 6 to 7 KB. Against libxkbcommon on
//! `xkbcomp`'s text of the same keymaps (layouts `us`; `us,de,fr,ru`; `de` with `keypad:oss`; `fr` with
//! `kpdl:commaoss`; `us` with `numpad:mac` and with `altwin:hyper_win`; `us,de,fr`), the resolver gives the same keypad
//! keysym for every keycode, modifier set and group: 0 differences in 761,856 comparisons. Groups past a keymap's own
//! count are not compared: a core event's group is already in the keymap's range.
//!
//! Modules: `tests` resolves replies built by hand; `oracle_tests` (ignored: it needs Xvfb, `setxkbmap` and
//! `xkbcomp`) compares the resolver with libxkbcommon on the same keymaps.

#[cfg(test)]
#[cfg(feature = "wayland")]
mod oracle_tests;
#[cfg(test)]
mod tests;

use x11rb::protocol::xkb::{GetMapReply, KeySymMap, KeyType, MapPart};
use x11rb::protocol::xproto::{Atom, ModMask};

use crate::keys::KeyMods;
use crate::keys::real_mods::{ModMap, RealMods};

/// `NoSymbol`: the keysym of a key or level that has none.
pub(crate) const NO_SYMBOL: u32 = 0;

/// The names of the virtual modifiers the map reports, in the order [`XkbMap::new`] takes their indices: Alt,
/// Super, Hyper, Meta and Num Lock.
pub(crate) const VIRTUAL_MOD_NAMES: [&str; 5] = ["Alt", "Super", "Hyper", "Meta", "NumLock"];

/// The parts of `GetMap` the map is made of, all asked for in full: the key types, the keys' symbols and the
/// virtual modifiers' real modifiers.
pub(crate) fn map_parts() -> MapPart {
    MapPart::KEY_TYPES | MapPart::KEY_SYMS | MapPart::VIRTUAL_MODS
}

/// The index of each virtual modifier named in `wanted` (atoms, in [`VIRTUAL_MOD_NAMES`]' order), from `GetNames`'
/// virtual modifier names: `virtual_mods` is the reply's mask, and `names` holds one atom per bit set in it, lowest
/// bit first. `None` for a name the keymap does not have; a wanted atom of 0 (a name the server has never seen)
/// matches nothing.
pub(crate) fn virtual_mod_indices(
    virtual_mods: u16,
    names: &[Atom],
    wanted: [Atom; 5],
) -> [Option<u8>; 5] {
    let mut indices = [None; 5];
    let mut names = names.iter();
    for index in 0..16u8 {
        if virtual_mods & (1 << index) == 0 {
            continue;
        }
        let Some(&name) = names.next() else { break };
        for (slot, &atom) in indices.iter_mut().zip(&wanted) {
            if atom != 0 && atom == name && slot.is_none() {
                *slot = Some(index);
            }
        }
    }
    indices
}

/// Why a `GetMap` reply cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum XkbMapError {
    /// The reply lacks a part the map needs ([`map_parts`]).
    #[error("the keymap reply has no {0}")]
    Missing(&'static str),
}

/// A key type: which real modifiers choose its level, and the level each combination of them gives.
#[derive(Debug)]
struct Type {
    /// The real modifiers that matter to the type.
    mods: u8,
    /// The active entries' (real modifiers, level); a combination with no entry is level 0.
    levels: Vec<(u8, u8)>,
}

/// One key's symbols: `groups` groups of `width` levels each, a key type per group, and the rule for a group past
/// its own.
#[derive(Debug)]
struct Key {
    types: [u8; 4],
    group_info: u8,
    width: u8,
    syms: Vec<u32>,
}

/// An X server's keymap, copied out of a `GetMap` reply (it holds none of x11rb's types), so it can cross threads.
#[derive(Debug)]
pub(crate) struct XkbMap {
    /// The type index of `types[0]`.
    first_type: u8,
    types: Vec<Type>,
    /// The keycode of `keys[0]`.
    first_key: u8,
    keys: Vec<Key>,
    mods: ModMap,
}

impl XkbMap {
    /// The map of a `GetMap` reply that holds [`map_parts`], with `vmods` the indices of the virtual modifiers Alt,
    /// Super, Hyper, Meta and Num Lock ([`virtual_mod_indices`]; `None` for one the keymap lacks). The reply's lists
    /// start at its `first_type` and `first_key_sym`.
    ///
    /// # Errors
    /// [`XkbMapError::Missing`] when the reply lacks the key types, the key symbols or the virtual modifiers.
    pub(crate) fn new(map: &GetMapReply, vmods: [Option<u8>; 5]) -> Result<Self, XkbMapError> {
        let types = map
            .map
            .types_rtrn
            .as_deref()
            .ok_or(XkbMapError::Missing("key types"))?;
        let keys = map
            .map
            .syms_rtrn
            .as_deref()
            .ok_or(XkbMapError::Missing("key symbols"))?;
        let real = map
            .map
            .vmods_rtrn
            .as_deref()
            .ok_or(XkbMapError::Missing("virtual modifiers"))?;
        let present = u16::from(map.virtual_mods);
        let [alt, super_, hyper, meta, num_lock] =
            vmods.map(|index| real_of_virtual(present, real, index));
        Ok(Self {
            first_type: map.first_type,
            types: types.iter().map(Type::of).collect(),
            first_key: map.first_key_sym,
            keys: keys.iter().map(Key::of).collect(),
            mods: ModMap::new(alt, super_, hyper, meta, num_lock),
        })
    }

    /// The keysym of the key `keycode` in the core event state `state` (bits 0 to 7 the real modifiers, 13 and 14
    /// the group); [`NO_SYMBOL`] when the map has none there.
    pub(crate) fn keysym(&self, keycode: u8, state: u16) -> u32 {
        self.resolve(keycode, state).unwrap_or(NO_SYMBOL)
    }

    /// The reported modifiers of the real modifiers `real` (a core event state's low byte).
    pub(crate) fn mods(&self, real: u8) -> KeyMods {
        self.mods.key_mods(RealMods::from_bits(real))
    }

    /// The map from real modifiers to the reported ones (the libxkbcommon comparison checks it).
    #[cfg(all(test, feature = "wayland"))]
    pub(crate) fn mod_map(&self) -> ModMap {
        self.mods
    }

    fn resolve(&self, keycode: u8, state: u16) -> Option<u32> {
        let key = self
            .keys
            .get(usize::from(keycode.checked_sub(self.first_key)?))?;
        let group = key.group(u8::try_from((state >> 13) & 0b11).ok()?)?;
        let type_index = key.types.get(usize::from(group))?;
        let key_type = self
            .types
            .get(usize::from(type_index.checked_sub(self.first_type)?))?;
        let level = key_type.level(low_byte(state));
        if level >= key.width {
            // A level past the key's width would read the next group's symbols.
            return None;
        }
        let index = usize::from(group)
            .checked_mul(usize::from(key.width))?
            .checked_add(usize::from(level))?;
        key.syms.get(index).copied()
    }
}

impl Type {
    fn of(t: &KeyType) -> Self {
        Self {
            mods: mask_bits(t.mods_mask),
            levels: t
                .map
                .iter()
                .filter(|entry| entry.active)
                .map(|entry| (mask_bits(entry.mods_mask), entry.level))
                .collect(),
        }
    }

    /// The level the real modifiers `real` choose: the active entry's whose modifiers equal those of `real` that
    /// matter to the type, else level 0.
    fn level(&self, real: u8) -> u8 {
        let mods = real & self.mods;
        self.levels
            .iter()
            .find(|&&(entry, _)| entry == mods)
            .map_or(0, |&(_, level)| level)
    }
}

impl Key {
    fn of(k: &KeySymMap) -> Self {
        Self {
            types: k.kt_index,
            group_info: k.group_info,
            width: k.width,
            syms: k.syms.clone(),
        }
    }

    /// The group `group` stands for on this key, by its out-of-range rule; `None` when the key has no group.
    fn group(&self, group: u8) -> Option<u8> {
        let groups = self.group_info & 0x0f;
        if groups == 0 {
            return None;
        }
        if group < groups {
            return Some(group);
        }
        Some(match self.group_info & 0xc0 {
            // Clamp into range.
            0x40 => groups - 1,
            // Redirect to the key's own group, or to the first when that is out of range too.
            0x80 => Some((self.group_info >> 4) & 0b11)
                .filter(|&target| target < groups)
                .unwrap_or(0),
            // Wrap into range.
            _ => group % groups,
        })
    }
}

/// The real modifiers of the virtual modifier `index`: `present` is the reply's mask of the virtual modifiers it
/// holds, and `real` one mask per bit set in it, lowest bit first. Empty when there is no such index, it is not in
/// the reply, or it maps to no real modifier.
fn real_of_virtual(present: u16, real: &[ModMask], index: Option<u8>) -> RealMods {
    let Some(bit) = index.and_then(|i| 1u16.checked_shl(u32::from(i))) else {
        return RealMods::EMPTY;
    };
    if present & bit == 0 {
        return RealMods::EMPTY;
    }
    // `bit` is a single set bit, so `bit - 1` is the bits below it.
    let position = (present & (bit - 1)).count_ones();
    usize::try_from(position)
        .ok()
        .and_then(|position| real.get(position))
        .map_or(RealMods::EMPTY, |&mask| {
            RealMods::from_bits(mask_bits(mask))
        })
}

/// A modifier mask's real modifiers (its low byte; the wire carries one byte).
pub(crate) fn mask_bits(mask: ModMask) -> u8 {
    low_byte(u16::from(mask))
}

fn low_byte(value: u16) -> u8 {
    value.to_le_bytes()[0]
}
