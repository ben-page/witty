//! The tray model and its menu actions.

use super::*;

#[test]
fn tray_model_is_set_only_on_change() {
    let h = start(Options::default());
    let v1 = one(vec![term(1, StatusView::Idle)]);
    h.view(v1.clone());
    assert_eq!(
        h.next_icon(),
        IconCall::Set(tray_model(&v1, &MenuState::default()).0)
    );
    h.view(v1.clone());
    // The tray worker handles calls in order: had the repeat set the model, that call would come first.
    h.menu(&v1, false, &TrayAction::HideUntilRestart, None);
    assert_eq!(h.next_icon(), IconCall::Hide);
    let v2 = one(vec![term(1, StatusView::NeedsYou)]);
    view_handled(&h, v2.clone());
    // A hidden icon gets no model: dropping it is the next tray call.
    h.enabled.send((true, false)).unwrap();
    assert_eq!(h.next_icon(), IconCall::Dropped);

    let h = start(Options::default());
    h.view(v2.clone());
    let IconCall::Set(m2) = h.next_icon() else {
        panic!("expected the new model");
    };
    assert_eq!(m2, tray_model(&v2, &MenuState::default()).0);
    assert!(m2.attention, "a terminal needs you");
}

/// Sends `v`, and returns once the service has handled it: the server's next message, a request to open the
/// Overview, has launched a window.
fn view_handled(h: &Harness, v: OverviewView) {
    h.view(v);
    h.send(ServerMsg::OpenOverview {
        request: OverviewRequest::Show,
    });
    h.next_launch();
}

/// The model for `v`, paused or not.
fn model(v: &OverviewView, paused: bool) -> IconCall {
    IconCall::Set(tray_model(v, &MenuState { paused }).0)
}

#[test]
fn a_pause_that_ends_offers_pause_again_without_a_view() {
    let h = start(Options::default());
    let t0 = *h.now.lock().unwrap();
    let v = prime_then(&h, StatusView::Idle);
    h.menu(&v, false, &TrayAction::PauseHour, None);
    h.taken(&v, true);
    assert_eq!(h.next_timer(), t0 + PAUSE_RECHECK);
    h.advance(Duration::from_hours(1));
    assert!(h.fire(), "the loop took the wake");
    // No view follows: the pause's end alone gives the menu Pause back.
    h.taken(&v, false);
}

#[test]
fn a_pause_until_tomorrow_ends_at_the_local_midnight() {
    let h = start(Options::default());
    let t0 = *h.now.lock().unwrap();
    let v = prime_then(&h, StatusView::Idle);
    h.menu(&v, false, &TrayAction::PauseUntilTomorrow, None);
    h.taken(&v, true);
    assert_eq!(h.next_timer(), t0 + PAUSE_RECHECK);
    // Half a recheck before midnight: still paused, and the timer waits exactly the rest.
    h.advance(MIDNIGHT.checked_sub(PAUSE_RECHECK / 2).unwrap());
    assert!(h.fire(), "the loop took the wake");
    assert_eq!(h.next_timer(), t0 + MIDNIGHT);
    h.advance(PAUSE_RECHECK / 2);
    assert!(h.fire(), "the loop took the wake");
    h.taken(&v, false);
}

#[test]
fn a_wake_before_the_pause_ends_changes_nothing_and_waits_again() {
    let h = start(Options::default());
    let v = prime_then(&h, StatusView::Idle);
    h.menu(&v, false, &TrayAction::PauseHour, None);
    h.taken(&v, true);
    let deadline = h.next_timer();
    assert!(h.fire(), "the loop took the early wake");
    assert_eq!(
        h.next_timer(),
        deadline,
        "still paused: the timer is armed again"
    );
    // Still paused, and no model was set for the early wake.
    let v2 = one(vec![term(1, StatusView::Done)]);
    h.view(v2.clone());
    assert_eq!(h.next_icon(), model(&v2, true));
}

#[test]
fn resume_disarms_the_pause_timer() {
    let h = start(Options::default());
    let v = prime_then(&h, StatusView::Idle);
    h.menu(&v, false, &TrayAction::PauseHour, None);
    h.taken(&v, true);
    h.next_timer();
    h.menu(&v, true, &TrayAction::Resume, None);
    h.taken(&v, false);
    h.advance(Duration::from_hours(1));
    // The loop re-armed with no pause before its next wait, dropping the old timer: nothing takes this wake.
    assert!(!h.fire(), "a disarmed timer's wake reaches nothing");
    let v2 = one(vec![term(1, StatusView::Done)]);
    h.view(v2.clone());
    assert_eq!(h.next_icon(), model(&v2, false));
}

#[test]
fn a_pause_ends_at_its_wall_clock_time_after_a_suspend() {
    let h = start(Options::default());
    let v = prime_then(&h, StatusView::Idle);
    h.menu(&v, false, &TrayAction::PauseHour, None);
    h.taken(&v, true);
    h.next_timer();
    // The monotonic clock stood still while the machine slept; the wall clock did not.
    h.suspend(Duration::from_hours(2));
    assert!(h.fire(), "the loop took the wake");
    h.taken(&v, false);
}

#[test]
fn a_notification_after_a_resume_is_shown_before_the_timer_fires() {
    let h = start(Options::default());
    let v = prime_then(&h, StatusView::Idle);
    h.menu(&v, false, &TrayAction::PauseHour, None);
    h.taken(&v, true);
    h.suspend(Duration::from_hours(2));
    h.view(one(vec![term(1, StatusView::NeedsYou)]));
    let n = h.next_note();
    assert_eq!(notified(&n).summary, "t1");
}

#[test]
fn the_pause_timer_waits_at_most_the_recheck() {
    let h = start(Options::default());
    let t0 = *h.now.lock().unwrap();
    let v = prime_then(&h, StatusView::Idle);
    h.menu(&v, false, &TrayAction::PauseHour, None);
    h.taken(&v, true);
    assert_eq!(h.next_timer(), t0 + PAUSE_RECHECK);
    h.advance(PAUSE_RECHECK);
    assert!(h.fire(), "the loop took the wake");
    assert_eq!(
        h.next_timer(),
        t0 + 2 * PAUSE_RECHECK,
        "still paused: armed for another slice"
    );
    // Half a recheck is left: the timer waits exactly the rest.
    h.advance(PAUSE_HOUR.checked_sub(PAUSE_RECHECK * 3 / 2).unwrap());
    assert!(h.fire(), "the loop took the wake");
    assert_eq!(h.next_timer(), t0 + PAUSE_HOUR);
}

#[test]
fn a_hidden_icon_gets_no_models_and_a_new_icon_does() {
    let h = start(Options::default());
    let v = prime_then(&h, StatusView::Idle);
    h.menu(&v, false, &TrayAction::HideUntilRestart, None);
    assert_eq!(h.next_icon(), IconCall::Hide);
    let v2 = one(vec![term(1, StatusView::Done)]);
    view_handled(&h, v2.clone());
    h.enabled.send((true, false)).unwrap();
    assert_eq!(
        h.next_icon(),
        IconCall::Dropped,
        "the hidden icon got no model"
    );
    h.enabled.send((true, true)).unwrap();
    assert_eq!(
        h.next_icon(),
        model(&v2, false),
        "a new icon gets the current model"
    );
}

#[test]
fn a_pause_that_ends_while_hidden_pushes_nothing() {
    let h = start(Options::default());
    let v = prime_then(&h, StatusView::Idle);
    h.menu(&v, false, &TrayAction::HideUntilRestart, None);
    assert_eq!(h.next_icon(), IconCall::Hide);
    h.menu(&v, false, &TrayAction::PauseHour, None);
    h.next_timer();
    h.advance(Duration::from_hours(1));
    assert!(h.fire(), "the loop took the wake");
    // The loop took the wake before this message, so it has handled the wake once this launches.
    view_handled(&h, v);
    h.enabled.send((true, false)).unwrap();
    assert_eq!(h.next_icon(), IconCall::Dropped);
}

#[test]
fn clear_pause_resume_from_the_menu() {
    let (gate_tx, gate) = unbounded();
    let release = |n| (0..n).for_each(|_| gate_tx.send(()).unwrap());
    release(2);
    let h = start(Options {
        gate: Some(gate),
        ..Options::default()
    });
    h.view(one(vec![
        term(1, StatusView::Idle),
        term(2, StatusView::Idle),
    ]));
    h.view(one(vec![
        term(1, StatusView::NeedsYou),
        term(2, StatusView::Failed),
    ]));
    let shown: Vec<_> = (0..2)
        .map(|_| notified(&h.next_note()).summary.clone())
        .collect();
    assert_eq!(shown, ["t1", "t2"]);
    // A third notification, held inside `notify`: the worker reported the first two ids before taking it.
    let v = one(vec![
        term(1, StatusView::NeedsYou),
        term(2, StatusView::Done),
    ]);
    h.view(v.clone());
    h.next_note();
    h.taken(&v, false);
    h.menu(&v, false, &TrayAction::ClearNotifications, None);
    // Paused for an hour: the menu offers Resume. Menu clicks are handled in order, so Clear was handled
    // before this model was set, while the third id was still unknown.
    h.menu(&v, false, &TrayAction::PauseHour, None);
    h.taken(&v, true);
    release(100);
    assert_eq!(h.next_note(), closed(1));
    assert_eq!(h.next_note(), closed(2));
    // The third was on its way when Clear came: it is closed as soon as it arrives.
    assert_eq!(h.next_note(), closed(3));

    // Changes notify nothing while paused.
    let quiet = one(vec![term(1, StatusView::Done), term(2, StatusView::Done)]);
    h.view(quiet.clone());
    h.taken(&quiet, true);
    h.menu(&quiet, true, &TrayAction::Resume, None);
    // Resumed (menu clicks and views arrive on different channels: wait for the unpaused menu).
    h.taken(&quiet, false);
    let v = one(vec![
        term(1, StatusView::Done),
        term(2, StatusView::NeedsYou),
    ]);
    h.view(v.clone());
    // The next notification is the one after Resume: t1's Done during the pause was dropped.
    let n = h.next_note();
    assert_eq!(notified(&n).summary, "t2");
    assert!(notified(&n).body.starts_with("Needs you"));

    // Until tomorrow: quiet until the local midnight, then notifying again.
    h.taken(&v, false);
    h.menu(&v, false, &TrayAction::PauseUntilTomorrow, None);
    h.taken(&v, true);
    h.advance(MIDNIGHT.checked_sub(Duration::from_secs(1)).unwrap());
    let before = one(vec![
        term(1, StatusView::Failed),
        term(2, StatusView::NeedsYou),
    ]);
    h.view(before.clone());
    h.taken(&before, true);
    h.advance(Duration::from_secs(2));
    h.view(one(vec![
        term(1, StatusView::Failed),
        term(2, StatusView::Done),
    ]));
    let n = h.next_note();
    assert_eq!(
        notified(&n).summary,
        "t2",
        "t1's Failed came before midnight"
    );
}

#[test]
fn hide_until_restart_and_permanently() {
    let h = start(Options::default());
    let empty = OverviewView::default();
    h.menu(&empty, false, &TrayAction::HideUntilRestart, None);
    assert_eq!(h.next_icon(), IconCall::Hide);
    // The writer runs before the hide is queued, so a write would be visible by now.
    assert!(
        h.writes.try_recv().is_err(),
        "until restart leaves the settings alone"
    );
    h.menu(&empty, false, &TrayAction::HidePermanently, None);
    assert_eq!(h.next_icon(), IconCall::Hide);
    h.writes
        .try_recv()
        .expect("permanently turns the setting off");
}

#[test]
fn a_hide_with_no_icon_leaves_the_next_icon_shown() {
    let h = start(Options::default());
    let v = prime_then(&h, StatusView::Idle);
    h.enabled.send((true, false)).unwrap();
    assert_eq!(h.next_icon(), IconCall::Dropped);
    // A click from the menu the host showed before the icon went.
    h.menu(&v, false, &TrayAction::HidePermanently, None);
    h.writes.recv_timeout(WAIT).expect("the setting is written");
    h.enabled.send((true, true)).unwrap();
    assert_eq!(
        h.next_icon(),
        model(&v, false),
        "a new icon gets the current model"
    );
}
