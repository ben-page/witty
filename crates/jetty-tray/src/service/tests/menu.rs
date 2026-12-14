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
    h.view(v2.clone());
    let IconCall::Set(m2) = h.next_icon() else {
        panic!("expected the new model");
    };
    assert_eq!(m2, tray_model(&v2, &MenuState::default()).0);
    assert!(m2.attention, "a terminal needs you");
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
