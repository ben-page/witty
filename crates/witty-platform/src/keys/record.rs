//! The one rule both taps name a key event by, and log it by: [`record`].

use super::keysyms::keypad_key;
use super::main_twin::main_twin;
use super::{HeldKeys, KeyAction, KeyMods, KeyRecord, RecordedKey};

/// The record of a key event with evdev code `code`, or `None`. A press has one when `keysym` (the key's keysym at
/// the event's state; `None` when the tap could not tell) is a keypad keysym, named by it, or else when `code` is a
/// keypad key's main twin, named by that; never when `code` is held already (an autorepeat). A release has one only
/// for a recorded press, named as that press was (the modifiers, and with them the keysym, may have changed since);
/// its `keysym` is not looked at. The record carries `mods`.
///
/// Key records are terminal input: a keypad record is logged at `trace` only, and a main twin's record never is (it
/// can be a digit of a password).
pub(crate) fn record(
    held: &mut HeldKeys,
    code: u32,
    action: KeyAction,
    keysym: Option<u32>,
    mods: KeyMods,
) -> Option<KeyRecord> {
    let key = match action {
        KeyAction::Press => {
            let key = keysym
                .and_then(keypad_key)
                .map(RecordedKey::Keypad)
                .or_else(|| main_twin(code).map(RecordedKey::MainTwin))?;
            if !held.press(code, key) {
                return None;
            }
            key
        }
        KeyAction::Release => held.release(code)?,
    };
    let record = KeyRecord {
        key,
        action,
        code,
        mods,
    };
    if matches!(key, RecordedKey::Keypad(_)) {
        tracing::trace!(?record, "keypad key");
    }
    Some(record)
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::{Arc, Mutex, OnceLock};

    use super::*;
    use crate::keys::KeypadKey;

    const KP_LEFT: u32 = 0xff96;
    /// Evdev codes: keypad 4, the main `5`, the `A` key.
    const KEYPAD_4: u32 = 75;
    const MAIN_5: u32 = 6;
    const KEY_A: u32 = 30;

    fn named(record: Option<KeyRecord>) -> Option<(RecordedKey, KeyAction)> {
        record.map(|r| (r.key, r.action))
    }

    #[test]
    fn a_press_is_named_by_its_keypad_keysym_else_its_place() {
        let mut held = HeldKeys::default();
        let press = KeyAction::Press;
        let left = record(&mut held, KEYPAD_4, press, Some(KP_LEFT), KeyMods::SHIFT);
        assert_eq!(
            left.map(|r| (r.key, r.mods)),
            Some((RecordedKey::Keypad(KeypadKey::Left), KeyMods::SHIFT))
        );
        let five = record(
            &mut held,
            MAIN_5,
            press,
            Some(u32::from(b'%')),
            KeyMods::EMPTY,
        );
        assert_eq!(
            named(five),
            Some((RecordedKey::MainTwin(KeypadKey::Kp5), press))
        );
        let a = record(
            &mut held,
            KEY_A,
            press,
            Some(u32::from(b'a')),
            KeyMods::EMPTY,
        );
        assert_eq!(a, None, "no keypad keysym, no twin");
        assert_eq!(
            named(record(&mut held, MAIN_5 + 1, press, None, KeyMods::EMPTY)),
            Some((RecordedKey::MainTwin(KeypadKey::Kp6), press)),
            "no keysym: by its place"
        );
    }

    #[test]
    fn a_held_code_is_an_autorepeat_and_a_release_keeps_its_presss_name() {
        let mut held = HeldKeys::default();
        let press = |held: &mut HeldKeys, keysym| {
            record(
                held,
                KEYPAD_4,
                KeyAction::Press,
                Some(keysym),
                KeyMods::EMPTY,
            )
        };
        assert!(press(&mut held, KP_LEFT).is_some());
        assert_eq!(press(&mut held, 0xffb4), None, "an autorepeat");
        let release = record(&mut held, KEYPAD_4, KeyAction::Release, None, KeyMods::CTRL);
        assert_eq!(
            release.map(|r| (r.key, r.mods)),
            Some((RecordedKey::Keypad(KeypadKey::Left), KeyMods::CTRL))
        );
        assert_eq!(
            record(
                &mut held,
                KEYPAD_4,
                KeyAction::Release,
                None,
                KeyMods::EMPTY
            ),
            None,
            "a release with no recorded press"
        );
    }

    /// What `f` logged on this thread, at every level.
    fn logged(f: impl FnOnce()) -> String {
        #[derive(Clone, Default)]
        struct Buf(Arc<Mutex<Vec<u8>>>);
        impl io::Write for Buf {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        // `tracing` decides once per log site whether anyone listens; with one subscriber registered it asks the
        // thread that reaches the site first. Two kept registered make it ask every one.
        static KEPT: OnceLock<[tracing::Dispatch; 2]> = OnceLock::new();
        KEPT.get_or_init(|| {
            let sink = || {
                tracing::Dispatch::new(
                    tracing_subscriber::fmt()
                        .with_max_level(tracing::Level::DEBUG)
                        .with_writer(io::sink)
                        .finish(),
                )
            };
            [sink(), sink()]
        });
        let buf = Buf::default();
        let sink = buf.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, f);
        String::from_utf8(buf.0.lock().unwrap().clone()).unwrap()
    }

    #[test]
    fn a_main_twins_record_is_never_logged_and_a_keypad_keys_is_at_trace() {
        let mut held = HeldKeys::default();
        let log = logged(|| {
            let five = |held: &mut HeldKeys, action| {
                record(held, MAIN_5, action, Some(u32::from(b'5')), KeyMods::EMPTY)
            };
            assert!(five(&mut held, KeyAction::Press).is_some());
            assert!(five(&mut held, KeyAction::Release).is_some());
        });
        assert_eq!(log, "", "a main twin's records");
        let log = logged(|| {
            let left = record(
                &mut held,
                KEYPAD_4,
                KeyAction::Press,
                Some(KP_LEFT),
                KeyMods::EMPTY,
            );
            assert!(left.is_some());
        });
        assert!(
            log.contains("TRACE") && log.contains("Left"),
            "the capture works: {log}"
        );
    }
}
