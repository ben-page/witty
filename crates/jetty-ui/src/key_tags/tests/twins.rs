//! A main key and its keypad twin, which egui reports alike: each event takes the record of its own key.

use std::io;
use std::sync::{Arc, Mutex, OnceLock};

use super::*;

/// The main 5 and Keypad 5, by their evdev codes.
const MAIN_5: (RecordedKey, u32) = (RecordedKey::MainTwin(KeypadKey::Kp5), 6);
const KP_5: (RecordedKey, u32) = (RecordedKey::Keypad(KeypadKey::Kp5), 76);

fn down((key, code): (RecordedKey, u32)) -> KeyRecord {
    KeyRecord {
        key,
        action: KeyAction::Press,
        code,
        mods: KeyMods::NUM_LOCK,
    }
}

fn up(key: (RecordedKey, u32)) -> KeyRecord {
    KeyRecord {
        action: KeyAction::Release,
        ..down(key)
    }
}

/// The tag an event of `key` should get: what `tag` returns.
#[allow(clippy::unnecessary_wraps)]
fn tagged((key, code): (RecordedKey, u32)) -> Option<KeyTag> {
    Some(KeyTag {
        key,
        code,
        mods: KeyMods::NUM_LOCK,
    })
}

/// egui's event for either 5: a press it calls first, a press it calls a repeat, a release.
fn first() -> Event {
    press(Key::Num5)
}

fn repeat() -> Event {
    key_event(Key::Num5, true, true, Modifiers::NONE)
}

fn release() -> Event {
    key_event(Key::Num5, false, false, Modifiers::NONE)
}

/// An event of `key` at the place `physical`.
fn event(key: Key, physical: Option<Key>, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: physical,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn a_repeat_flagged_press_takes_its_record() {
    // egui knows one `Num5`, so the second twin's press comes as a repeat.
    for (one, two) in [(MAIN_5, KP_5), (KP_5, MAIN_5)] {
        let mut rig = Rig::new();
        rig.frame(&[down(one)]);
        assert_eq!(rig.tag(&first()), tagged(one));
        rig.frame(&[down(two)]);
        assert_eq!(rig.tag(&repeat()), tagged(two));
        assert_eq!(rig.tag(&repeat()), None, "an autorepeat has no record");
        assert!(rig.tagger.is_down(one.1) && rig.tagger.is_down(two.1));
    }
}

#[test]
fn an_autorepeat_takes_no_later_keys_record() {
    let kp4 = (RecordedKey::Keypad(KeypadKey::Kp4), 75);
    let mut rig = Rig::new();
    rig.frame(&[down(KP_5)]);
    assert_eq!(rig.tag(&first()), tagged(KP_5));
    rig.frame(&[down(kp4)]);
    assert_eq!(rig.tag(&repeat()), None);
    assert_eq!(rig.tag(&press(Key::Num4)), tagged(kp4));
}

#[test]
fn twins_pressed_in_one_frame_keep_their_order() {
    for (one, two) in [(MAIN_5, KP_5), (KP_5, MAIN_5)] {
        let mut rig = Rig::new();
        rig.frame(&[down(one), down(two), up(one), up(two)]);
        assert_eq!(rig.tag(&first()), tagged(one));
        assert_eq!(rig.tag(&repeat()), tagged(two));
        assert_eq!(rig.tag(&release()), tagged(one));
        assert_eq!(rig.tag(&release()), tagged(two));
        assert_eq!(rig.pending().len(), 0);
    }
}

#[test]
fn an_autorepeat_leaves_its_keys_next_press_its_record() {
    // Held, up and down again in one frame: the autorepeat comes before both.
    let mut rig = Rig::new();
    rig.frame(&[down(KP_5)]);
    assert_eq!(rig.tag(&first()), tagged(KP_5));
    rig.frame(&[up(KP_5), down(KP_5)]);
    assert_eq!(rig.tag(&repeat()), None);
    assert_eq!(rig.tag(&release()), tagged(KP_5));
    assert_eq!(rig.tag(&first()), tagged(KP_5));
}

#[test]
fn a_released_key_is_down_to_the_end_of_its_frame() {
    let mut rig = Rig::new();
    rig.frame(&[down(KP_5)]);
    assert_eq!(rig.tag(&first()), tagged(KP_5));
    // Its second release record is of a press egui never reported: no second release of the first press.
    rig.frame(&[up(KP_5)]);
    assert_eq!(rig.tag(&release()), tagged(KP_5));
    assert!(
        rig.tagger.is_down(KP_5.1),
        "events before its release are its"
    );
    assert_eq!(rig.tag(&release()), None);
    rig.frame(&[]);
    assert!(!rig.tagger.is_down(KP_5.1));
}

#[test]
fn a_release_record_no_event_claims_takes_its_key_off_the_down_list() {
    let mut rig = Rig::new();
    rig.frame(&[down(KP_5)]);
    assert_eq!(rig.tag(&first()), tagged(KP_5));
    rig.frame(&[up(KP_5)]);
    rig.frame(&[]);
    assert!(rig.tagger.is_down(KP_5.1), "its release may still come");
    rig.frame(&[]);
    assert!(!rig.tagger.is_down(KP_5.1));
}

#[test]
fn a_release_takes_the_record_of_the_key_that_went_down() {
    // The main 5's events went to an input method, so its release record waits with no release to come.
    let mut rig = Rig::new();
    rig.frame(&[down(KP_5)]);
    assert_eq!(rig.tag(&first()), tagged(KP_5));
    rig.frame(&[up(MAIN_5)]);
    rig.frame(&[up(KP_5)]);
    assert_eq!(rig.tag(&release()), tagged(KP_5));
}

#[test]
fn a_release_drops_its_keys_press_record() {
    // Keypad 5 is held and the main 5's press took no record: its release ends the press record too, or the next
    // Keypad 5 press would take it.
    let mut rig = Rig::new();
    rig.frame(&[down(KP_5)]);
    assert_eq!(rig.tag(&first()), tagged(KP_5));
    rig.frame(&[down(MAIN_5), up(MAIN_5), up(KP_5), down(KP_5)]);
    assert_eq!(rig.tag(&release()), tagged(KP_5));
    assert_eq!(rig.tag(&release()), tagged(MAIN_5));
    assert_eq!(rig.tag(&first()), tagged(KP_5));
}

#[test]
fn a_release_is_matched_by_its_presss_physical_key() {
    // Num Lock goes off while Keypad 4 is held: its release comes as `ArrowLeft`.
    let kp4 = (RecordedKey::Keypad(KeypadKey::Kp4), 75);
    let mut rig = Rig::new();
    rig.frame(&[down(kp4)]);
    assert_eq!(rig.tag(&press(Key::Num4)), tagged(kp4));
    rig.frame(&[up(kp4)]);
    let up_as_left = event(Key::ArrowLeft, Some(Key::Num4), false);
    assert_eq!(rig.tag(&up_as_left), tagged(kp4));
    // The keypad's decimal key has no physical key in egui; the main Delete has one.
    let decimal = |key, pressed| event(key, None, pressed);
    let kp_decimal = (RecordedKey::Keypad(KeypadKey::Decimal), 83);
    rig.frame(&[down(kp_decimal), up(kp_decimal)]);
    assert_eq!(rig.tag(&decimal(Key::Period, true)), tagged(kp_decimal));
    let main_delete = key_event(Key::Delete, false, false, Modifiers::NONE);
    assert_eq!(rig.tag(&main_delete), None);
    assert_eq!(rig.tag(&decimal(Key::Delete, false)), tagged(kp_decimal));
    // On a layout whose decimal key types a comma.
    let kp_separator = (RecordedKey::Keypad(KeypadKey::Separator), 83);
    rig.frame(&[down(kp_separator), up(kp_separator)]);
    assert_eq!(rig.tag(&decimal(Key::Comma, true)), tagged(kp_separator));
    assert_eq!(rig.tag(&decimal(Key::Delete, false)), tagged(kp_separator));
}

#[test]
fn a_main_twin_is_matched_by_its_place() {
    // A French layout types `'` on the 4's place, and egui names the key by what it types.
    let main_4 = (RecordedKey::MainTwin(KeypadKey::Kp4), 5);
    let mut rig = Rig::new();
    rig.frame(&[down(main_4)]);
    let quote = Event::Key {
        key: Key::Quote,
        physical_key: Some(Key::Num4),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    assert_eq!(rig.tag(&press(Key::Quote)), None, "the quote key itself");
    assert_eq!(rig.tag(&quote), tagged(main_4));
}

/// A rig whose tap answers, so a record can be late.
fn answering() -> Rig {
    let rig = Rig::new();
    rig.tap.set_mods(Some(KeyMods::NUM_LOCK));
    rig
}

#[test]
fn a_late_record_does_not_tag_the_next_press() {
    let mut rig = answering();
    rig.frame(&[]);
    assert_eq!(
        rig.tag(&first()),
        None,
        "Keypad 5, its record still to come"
    );
    rig.frame(&[down(KP_5), down(MAIN_5)]);
    assert!(rig.tagger.is_down(KP_5.1));
    assert_eq!(rig.tag(&repeat()), tagged(MAIN_5));
}

#[test]
fn a_late_record_tags_no_autorepeat_of_its_own_press() {
    let mut rig = answering();
    rig.frame(&[]);
    assert_eq!(rig.tag(&first()), None);
    rig.frame(&[down(KP_5)]);
    assert_eq!(rig.tag(&repeat()), None, "the press it is late for went on");
    rig.frame(&[up(KP_5)]);
    assert_eq!(rig.tag(&release()), tagged(KP_5));
}

#[test]
fn a_late_release_record_does_not_tag_the_next_release() {
    // The main 5's tap, its records late, then Keypad 5's: each release is its own key's.
    let mut rig = answering();
    rig.frame(&[]);
    assert_eq!(rig.tag(&first()), None);
    assert_eq!(rig.tag(&release()), None);
    rig.frame(&[down(MAIN_5), up(MAIN_5), down(KP_5)]);
    assert!(!rig.tagger.is_down(MAIN_5.1));
    assert_eq!(rig.tag(&first()), tagged(KP_5));
    rig.frame(&[up(KP_5)]);
    assert_eq!(rig.tag(&release()), tagged(KP_5));
}

#[test]
fn a_release_before_a_late_press_is_not_its_release() {
    // Keypad 5's release record is lost, and the main 5's press in that frame is late: the main 5 is held, so its
    // record is no later press's.
    let mut rig = answering();
    rig.frame(&[down(KP_5)]);
    assert_eq!(rig.tag(&first()), tagged(KP_5));
    rig.frame(&[]);
    assert_eq!(rig.tag(&release()), None);
    assert_eq!(rig.tag(&first()), None);
    rig.frame(&[down(MAIN_5)]);
    assert_eq!(rig.tag(&repeat()), None);
}

#[test]
fn a_late_release_record_goes_by_its_presss_physical_key() {
    // Num Lock went off while Keypad 4 was held, so its release came as `ArrowLeft`.
    let kp4 = (RecordedKey::Keypad(KeypadKey::Kp4), 75);
    let mut rig = answering();
    rig.frame(&[down(kp4)]);
    assert_eq!(rig.tag(&press(Key::Num4)), tagged(kp4));
    rig.frame(&[]);
    assert_eq!(
        rig.tag(&event(Key::ArrowLeft, Some(Key::Num4), false)),
        None
    );
    rig.frame(&[up(kp4)]);
    assert!(!rig.tagger.is_down(kp4.1));
}

#[test]
fn a_press_that_never_had_a_record_does_not_rob_the_next() {
    let mut rig = answering();
    rig.frame(&[]);
    assert_eq!(rig.tag(&first()), None);
    assert_eq!(rig.tag(&release()), None);
    rig.frame(&[down(KP_5)]);
    assert_eq!(rig.tag(&first()), tagged(KP_5));
}

#[test]
fn a_debt_lasts_one_frame() {
    let mut rig = answering();
    rig.frame(&[]);
    assert_eq!(rig.tag(&first()), None);
    rig.frame(&[]);
    rig.frame(&[down(MAIN_5)]);
    assert_eq!(rig.tag(&repeat()), tagged(MAIN_5));
}

#[test]
fn with_no_answer_from_the_tap_no_record_is_late() {
    // Before the tap is ready no record is on its way for the keys pressed then.
    let mut rig = Rig::new();
    rig.frame(&[]);
    assert_eq!(rig.tag(&first()), None);
    rig.frame(&[down(MAIN_5)]);
    assert_eq!(rig.tag(&repeat()), tagged(MAIN_5));
}

#[test]
fn forget_drops_down_keys_and_debts() {
    let mut rig = answering();
    rig.frame(&[down(MAIN_5), down(KP_5)]);
    assert_eq!(rig.tag(&first()), tagged(MAIN_5));
    assert_eq!(rig.tag(&repeat()), tagged(KP_5));
    rig.tagger.forget();
    assert!(!rig.tagger.is_down(MAIN_5.1) && !rig.tagger.is_down(KP_5.1));
    assert_eq!(rig.tag(&first()), None);
    rig.tagger.forget();
    rig.frame(&[down(MAIN_5)]);
    assert_eq!(rig.tag(&repeat()), tagged(MAIN_5));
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
    // `tracing` decides once per log site whether anyone listens; with one subscriber registered it asks the thread
    // that reaches the site first. Two kept registered make it ask every one.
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
fn a_main_twins_tag_is_never_logged_and_a_keypad_keys_is_at_trace() {
    let mut rig = Rig::new();
    rig.frame(&[down(MAIN_5), up(MAIN_5)]);
    let log = logged(|| {
        assert_eq!(rig.tag(&first()), tagged(MAIN_5));
        assert_eq!(rig.tag(&release()), tagged(MAIN_5));
    });
    assert_eq!(log, "", "a main twin's tags");
    rig.frame(&[down(KP_5)]);
    let log = logged(|| assert_eq!(rig.tag(&first()), tagged(KP_5)));
    assert!(
        log.contains("TRACE") && log.contains("Kp5"),
        "the capture works: {log}"
    );
}
