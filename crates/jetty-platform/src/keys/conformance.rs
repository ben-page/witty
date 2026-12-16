//! The contract suite for [`KeyTap`], for the adapters' own tests. Compiled under `cfg(test)` and the `conformance`
//! feature.

use crate::keys::{KeyAction, KeyMods, KeyRecord, KeyTap, KeypadKey, MAX_KEY_RECORDS, RecordedKey};

/// Checks `primed` against the [`KeyTap`] contract. `primed` holds exactly `expected` and nothing else, and starts
/// with no key held: the records it drains are the whole of its history. `expected` must itself obey the contract.
///
/// # Panics
///
/// When the tap appends out of order, clears or reorders what `out` held, returns anything again on a second
/// `drain`, or changes `mods_now` by draining; when a release record has no open press with its code, names a
/// different key than its press, or a code gets a second press record before its release; also when `expected` is
/// longer than [`MAX_KEY_RECORDS`] (no tap may append more).
pub fn key_tap_conformance<T: KeyTap>(mut primed: T, expected: &[KeyRecord]) {
    assert!(
        expected.len() <= MAX_KEY_RECORDS,
        "the expected records exceed MAX_KEY_RECORDS"
    );
    let before = primed.mods_now();

    // A record no test would expect, to prove `drain` appends rather than clears.
    let marker = KeyRecord {
        key: RecordedKey::Keypad(KeypadKey::Begin),
        action: KeyAction::Release,
        code: u32::MAX,
        mods: KeyMods::EMPTY,
    };
    let mut out = vec![marker];
    primed.drain(&mut out);
    assert_eq!(
        out.first(),
        Some(&marker),
        "drain must append to `out`, never clear it"
    );
    assert_eq!(
        &out[1..],
        expected,
        "drain must append the records in arrival order, each once"
    );
    assert_eq!(primed.mods_now(), before, "drain must not change mods_now");

    primed.drain(&mut out);
    assert_eq!(
        out.len(),
        expected.len() + 1,
        "a second drain with nothing new must append nothing"
    );
    assert_eq!(
        primed.mods_now(),
        before,
        "a second drain must not change mods_now"
    );

    let mut open: Vec<(u32, RecordedKey)> = Vec::new();
    for record in &out[1..] {
        match record.action {
            KeyAction::Press => {
                assert!(
                    open.iter().all(|&(code, _)| code != record.code),
                    "a code must get no second press record before its release record: {record:?}"
                );
                open.push((record.code, record.key));
            }
            KeyAction::Release => {
                let at = open.iter().position(|&(code, _)| code == record.code);
                let at = at.unwrap_or_else(|| {
                    panic!("a release record must follow a press record of its code: {record:?}")
                });
                let (_, key) = open.remove(at);
                assert_eq!(
                    key, record.key,
                    "a release record must name the key its press record named: {record:?}"
                );
            }
        }
    }
}
