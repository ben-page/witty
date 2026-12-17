//! Keymap reads, failed reads, a lost connection and a helper's outcomes, on the pure schedule; and a settled pump.

use super::*;
use crate::conformance::allocations;
use crate::x11::retry::{RETRY_FIRST, just_before};

#[test]
fn two_map_changes_during_a_read_ask_for_one_more() {
    let mut tap = on();
    let t0 = Instant::now();
    let new_keyboard = Event::XkbNewKeyboardNotify(NewKeyboardNotifyEvent::default());
    assert_eq!(tap.event(&new_keyboard), Needs::KeymapRead);
    assert_eq!(tap.event(&map_notify()), Needs::KeymapRead);
    assert_eq!(tap.event(&press(KEYPAD_4, 0)), Needs::Nothing);
    assert_eq!(tap.plan.next(t0), None, "nothing planned by `event` alone");

    tap.take_event(&map_notify());
    assert_eq!(tap.plan.next(t0), Some(Job::Read));
    tap.take_event(&map_notify());
    tap.take_event(&new_keyboard);
    assert_eq!(tap.plan.next(t0), None, "one read at a time");
    tap.finished(Ok(Done::Read(map())), t0);
    assert_eq!(tap.plan.next(t0), Some(Job::Read), "one more");
    tap.finished(Ok(Done::Read(map())), t0);
    assert_eq!(tap.plan.next(t0), None, "not one each");
    assert!(tap.mods_now().is_some(), "on");
}

#[test]
fn a_failed_read_turns_the_tap_off_until_a_read_succeeds() {
    let mut tap = on();
    let t0 = Instant::now();
    feed(&mut tap, &[press(KEYPAD_4, MOD2)]);
    tap.take_event(&map_notify());
    assert_eq!(tap.plan.next(t0), Some(Job::Read));
    let failed = PlatformError::X11 {
        context: "keymap",
        message: "test".to_owned(),
    };
    tap.finished(Err(Failure::from(failed)), t0);
    assert_eq!(tap.mods_now(), None, "off");
    assert_eq!(
        feed(&mut tap, &[release(KEYPAD_4, MOD2), press(KEYPAD_4, MOD2)]),
        [],
        "no record while off"
    );
    assert_eq!(tap.plan.next(just_before(t0 + RETRY_FIRST)), None);
    assert_eq!(tap.plan.next(t0 + RETRY_FIRST), Some(Job::Read));
    tap.finished(Ok(Done::Read(map())), t0 + RETRY_FIRST);
    assert!(tap.mods_now().is_some(), "on again");
    let got = feed(&mut tap, &[release(KEYPAD_4, MOD2), press(KEYPAD_4, MOD2)]);
    assert_eq!(
        got.iter().map(|r| r.action).collect::<Vec<_>>(),
        [KeyAction::Press],
        "the press held while off was forgotten"
    );
}

#[test]
fn a_lost_connection_drops_held_keys_keeps_the_queue_and_backs_off() {
    let mut tap = on();
    let t0 = Instant::now();
    tap.take_event(&press(KEYPAD_4, MOD2));
    let lost = PlatformError::X11 {
        context: "key events",
        message: "test".to_owned(),
    };
    tap.lose(t0, &lost);
    assert_eq!(tap.mods_now(), None);
    let mut out = Vec::new();
    tap.drain(&mut out);
    assert_eq!(
        out,
        [rec(
            kp(KeypadKey::Kp4),
            KeyAction::Press,
            KEYPAD_4,
            KeyMods::NUM_LOCK
        )],
        "the records of events that happened stay"
    );
    tap.map = Some(map());
    assert_eq!(
        feed(&mut tap, &[release(KEYPAD_4, MOD2)]),
        [],
        "the held keys went with the connection"
    );
    assert_eq!(tap.plan.next(just_before(t0 + RETRY_FIRST)), None);
    assert_eq!(tap.plan.next(t0 + RETRY_FIRST), Some(Job::Connect));
}

#[test]
fn a_pump_behind_its_backlog_cannot_tell_the_modifiers() {
    let mut tap = on();
    let mut left = MAX_EVENTS_PER_PUMP + 1;
    let mut poll = || {
        Ok((left > 0).then(|| {
            left -= 1;
            state_notify(MOD4)
        }))
    };
    assert!(tap.read_events(&mut poll).is_ok());
    assert_eq!(
        tap.mods_now(),
        None,
        "stopped at the cap: a backlog's modifiers"
    );
    assert!(tap.read_events(&mut poll).is_ok());
    assert_eq!(tap.mods_now(), Some(KeyMods::SUPER), "read to the end");
}

#[test]
fn a_helper_that_ends_without_an_outcome_counts_as_failed() {
    let mut tap = offline();
    let t0 = Instant::now();
    assert_eq!(tap.plan.next(t0), Some(Job::Connect));
    let (tx, rx) = crossbeam_channel::bounded(1);
    drop(tx);
    tap.helper = Some(rx);
    tap.pump(t0);
    assert!(tap.helper.is_none(), "taken");
    assert_eq!(tap.plan.next(t0), None, "the backoff runs");
}

#[test]
fn a_settled_pump_allocates_nothing() {
    let mut tap = on();
    let t0 = Instant::now();
    tap.pump(t0);
    let ((), n) = allocations(|| tap.pump(t0));
    assert_eq!(n, 0, "allocations in a settled pump");
}

#[test]
fn a_helpers_outcome_crosses_threads() {
    fn send<T: Send>() {}
    send::<Outcome>();
}
