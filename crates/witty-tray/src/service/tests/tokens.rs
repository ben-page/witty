//! Stale clicks, and the activation tokens a click carries or the service makes.

use super::*;

#[test]
fn a_stale_menu_click_never_runs_another_action() {
    let h = start(Options::default());
    let before = one(vec![term(1, StatusView::Idle), term(2, StatusView::Idle)]);
    h.view(before.clone());
    h.taken(&before, false);
    let reveal_t1 = menu_id(&before, false, &TrayAction::Reveal(tid(1)));
    let until_restart = menu_id(&before, false, &TrayAction::HideUntilRestart);
    // t1 closes; the host still shows the old menu and reports its ids.
    let after = one(vec![term(2, StatusView::Idle)]);
    h.view(after.clone());
    h.taken(&after, false);
    for id in [reveal_t1, until_restart] {
        h.tray.send(TrayEvent::Menu { id, token: None }).unwrap();
    }
    // Clicks are handled in order: by the Hide, the stale Reveal has been handled too.
    assert_eq!(h.next_icon(), IconCall::Hide);
    assert!(
        h.out.try_recv().is_err(),
        "the gone terminal's id revealed nothing"
    );
    assert!(
        h.writes.try_recv().is_err(),
        "Until Next Launch stayed Until Next Launch"
    );
}

#[test]
fn a_notification_withdrawn_on_its_way_is_closed_when_it_arrives() {
    let (gate_tx, gate) = unbounded();
    let h = start(Options {
        gate: Some(gate),
        ..Options::default()
    });
    prime_then(&h, StatusView::NeedsYou);
    h.next_note(); // held inside `notify`: its id is not known yet
    // The user looks at the terminal (it also changes, so the tray shows when the view was taken).
    let mut seen = term(1, StatusView::Failed);
    seen.looking = true;
    let seen = one(vec![seen]);
    h.view(seen.clone());
    h.taken(&seen, false);
    gate_tx.send(()).unwrap();
    assert_eq!(h.next_note(), closed(1), "closed as soon as its id arrives");
}

#[test]
fn invalid_tokens_never_reach_the_server_or_a_window() {
    let h = start(Options::default());
    h.tray
        .send(TrayEvent::Activated {
            token: Some("has space".into()),
        })
        .unwrap();
    assert_eq!(
        h.next_out(),
        ClientMsg::ShowOverview {
            activation_token: None,
            request: OverviewRequest::Show,
        }
    );
    h.send(ServerMsg::OpenOverview {
        request: OverviewRequest::Show,
    });
    assert_eq!(
        h.next_launch(),
        (Launch::Overview(OverviewRequest::Show), None)
    );
    let empty = OverviewView::default();
    h.menu(
        &empty,
        false,
        &TrayAction::NewWindow,
        Some(&"t".repeat(257)),
    );
    assert_eq!(
        h.next_launch(),
        (Launch::NewWorkspace, None),
        "too long for the wire"
    );
    h.menu(
        &empty,
        false,
        &TrayAction::NewWindow,
        Some(&"t".repeat(256)),
    );
    assert_eq!(
        h.next_launch(),
        (Launch::NewWorkspace, Some("t".repeat(256)))
    );
}

pub(super) fn wire(token: &str) -> witty_protocol::WireToken {
    witty_protocol::WireToken::try_new(token).expect("a valid token")
}

pub(super) fn with_fake(answer: Option<&str>) -> (Harness, FakeClickToken) {
    let fake = FakeClickToken::answering(answer);
    let h = start(Options {
        click_token: fake.clone(),
        ..Options::default()
    });
    (h, fake)
}

#[test]
fn a_click_with_a_host_token_makes_none() {
    let (h, fake) = with_fake(Some("made"));
    h.tray
        .send(TrayEvent::Activated {
            token: Some("host".into()),
        })
        .unwrap();
    assert_eq!(
        h.next_out(),
        ClientMsg::ShowOverview {
            activation_token: Some(wire("host")),
            request: OverviewRequest::Show,
        }
    );
    assert_eq!(fake.calls(), 0);
}

/// A Wayland host's token for a click is useless to an X11 window (it carries no X server time): the made one goes.
#[test]
fn a_tray_click_whose_host_token_the_display_cannot_use_sends_the_made_one() {
    let mut fake = FakeClickToken::answering(Some("made"));
    fake.unusable = Some("kwin-535");
    let h = start(Options {
        click_token: fake.clone(),
        ..Options::default()
    });
    h.tray
        .send(TrayEvent::Activated {
            token: Some("kwin-535".into()),
        })
        .unwrap();
    assert_eq!(
        h.next_out(),
        ClientMsg::ShowOverview {
            activation_token: Some(wire("made")),
            request: OverviewRequest::Show,
        }
    );
    assert_eq!(fake.calls(), 1);
}

#[test]
fn a_new_window_click_whose_host_token_the_display_cannot_use_launches_with_the_made_one() {
    let mut fake = FakeClickToken::answering(Some("made"));
    fake.unusable = Some("kwin-535");
    let h = start(Options {
        click_token: fake.clone(),
        ..Options::default()
    });
    let empty = prime_then(&h, StatusView::Idle);
    h.menu(&empty, false, &TrayAction::NewWindow, Some("kwin-535"));
    assert_eq!(h.next_launch(), (Launch::NewWorkspace, Some("made".into())));
    assert_eq!(fake.calls(), 1);
}

#[test]
fn a_tray_click_with_no_token_sends_the_made_one() {
    let (h, fake) = with_fake(Some("made"));
    h.tray.send(TrayEvent::Activated { token: None }).unwrap();
    assert_eq!(
        h.next_out(),
        ClientMsg::ShowOverview {
            activation_token: Some(wire("made")),
            request: OverviewRequest::Show,
        }
    );
    assert_eq!(fake.calls(), 1);
}

#[test]
fn a_made_token_is_kept_for_the_window_the_server_asks_for() {
    let (h, _fake) = with_fake(Some("made"));
    h.tray.send(TrayEvent::Activated { token: None }).unwrap();
    assert!(matches!(h.next_out(), ClientMsg::ShowOverview { .. }));
    h.send(ServerMsg::OpenOverview {
        request: OverviewRequest::Show,
    });
    assert_eq!(
        h.next_launch(),
        (Launch::Overview(OverviewRequest::Show), Some("made".into()))
    );
}

#[test]
fn a_maker_with_no_token_leaves_the_message_without_one() {
    let (h, fake) = with_fake(None);
    h.tray.send(TrayEvent::Activated { token: None }).unwrap();
    assert_eq!(
        h.next_out(),
        ClientMsg::ShowOverview {
            activation_token: None,
            request: OverviewRequest::Show,
        }
    );
    assert_eq!(fake.calls(), 1);
}

#[test]
fn a_made_token_that_breaks_the_rule_is_dropped() {
    let (h, _fake) = with_fake(Some("has space"));
    h.tray.send(TrayEvent::Activated { token: None }).unwrap();
    assert_eq!(
        h.next_out(),
        ClientMsg::ShowOverview {
            activation_token: None,
            request: OverviewRequest::Show,
        }
    );
}

#[test]
fn menu_clicks_that_use_a_token_make_one_each() {
    let (h, fake) = with_fake(Some("made"));
    let v = prime_then(&h, StatusView::Idle);
    h.menu(&v, false, &TrayAction::Reveal(tid(1)), None);
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(1),
            activation_token: Some(wire("made")),
        }
    );
    h.menu(&v, false, &TrayAction::OpenOverview, None);
    assert_eq!(
        h.next_out(),
        ClientMsg::ShowOverview {
            activation_token: Some(wire("made")),
            request: OverviewRequest::Show,
        }
    );
    h.menu(&v, false, &TrayAction::CloseAll, None);
    assert_eq!(
        h.next_out(),
        ClientMsg::ShowOverview {
            activation_token: Some(wire("made")),
            request: OverviewRequest::ConfirmQuitAll,
        }
    );
    h.menu(&v, false, &TrayAction::NewWindow, None);
    assert_eq!(h.next_launch(), (Launch::NewWorkspace, Some("made".into())));
    assert_eq!(fake.calls(), 4);
}

#[test]
fn menu_actions_without_a_token_make_none() {
    let (h, fake) = with_fake(Some("made"));
    let v = prime_then(&h, StatusView::Idle);
    h.menu(&v, false, &TrayAction::PauseHour, None);
    h.menu(&v, true, &TrayAction::Resume, None);
    h.menu(&v, false, &TrayAction::ClearNotifications, None);
    h.menu(&v, false, &TrayAction::HideUntilRestart, None);
    // The loop handles events in order: this one, handled, means the others were.
    h.menu(&v, false, &TrayAction::NewWindow, None);
    h.next_launch();
    assert_eq!(fake.calls(), 1, "only the new window's click made one");
}

#[test]
fn a_server_asked_launch_makes_none() {
    let (h, fake) = with_fake(Some("made"));
    h.send(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(3),
    });
    assert_eq!(
        h.next_launch(),
        (Launch::AttachWorkspace(WorkspaceId::from(3)), None)
    );
    h.send(ServerMsg::OpenOverview {
        request: OverviewRequest::Show,
    });
    assert_eq!(
        h.next_launch(),
        (Launch::Overview(OverviewRequest::Show), None)
    );
    assert_eq!(fake.calls(), 0);
}

#[test]
fn a_notification_click_with_no_token_makes_one() {
    let (h, fake) = with_fake(Some("made"));
    prime_then(&h, StatusView::NeedsYou);
    h.next_note();
    h.broadcast(&NotificationEvent::Clicked { id: 1, token: None });
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(1),
            activation_token: Some(wire("made")),
        }
    );
    assert_eq!(fake.calls(), 1);
}

#[test]
fn a_replayed_early_click_makes_one_token_once() {
    let fake = FakeClickToken::answering(Some("made"));
    let (gate_tx, gate) = unbounded();
    let h = start(Options {
        gate: Some(gate),
        click_token: fake.clone(),
        ..Options::default()
    });
    prime_then(&h, StatusView::NeedsYou);
    h.next_note();
    h.broadcast(&NotificationEvent::Clicked { id: 1, token: None });
    gate_tx.send(()).unwrap();
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(1),
            activation_token: Some(wire("made")),
        }
    );
    assert_eq!(fake.calls(), 1);
}

#[test]
fn a_notification_click_with_a_host_token_makes_none() {
    let (h, fake) = with_fake(Some("made"));
    prime_then(&h, StatusView::NeedsYou);
    h.next_note();
    h.broadcast(&NotificationEvent::Clicked {
        id: 1,
        token: Some("host".into()),
    });
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(1),
            activation_token: Some(wire("host")),
        }
    );
    assert_eq!(fake.calls(), 0);
}
