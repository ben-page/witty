//! A notification server that restarts: what the service forgets and what it asks again.

use super::*;

#[test]
fn a_restarted_notification_server_forgets_what_was_on_screen() {
    let h = start(Options {
        caps: Some(false),
        ..Options::default()
    });
    h.cap_calls.recv_timeout(WAIT).unwrap(); // the read at start
    h.view(one(vec![
        term(1, StatusView::Idle),
        term(2, StatusView::Idle),
    ]));
    let v = one(vec![
        term(1, StatusView::NeedsYou),
        term(2, StatusView::Idle),
    ]);
    h.view(v.clone());
    h.taken(&v, false);
    assert_eq!(notified(&h.next_note()).summary, "t1"); // id 1

    // A click waits for an id (7) the service does not know yet; then the server restarts and numbers again
    // from 7. The service has handled the change once it asks for the capabilities again.
    h.broadcast(&NotificationEvent::Clicked { id: 7, token: None });
    h.next_id.store(6, Ordering::SeqCst);
    h.replace_server(":1.2");
    h.cap_calls.recv_timeout(WAIT).unwrap();

    // A click on the old server's id 1 reveals nothing.
    h.broadcast(&NotificationEvent::Clicked {
        id: 1,
        token: Some("old".into()),
    });
    // Clear All Notifications closes nothing (a pause and a resume order it before what follows).
    h.menu(&v, false, &TrayAction::ClearNotifications, None);
    h.menu(&v, false, &TrayAction::PauseHour, None);
    h.taken(&v, true);
    h.menu(&v, true, &TrayAction::Resume, None);
    h.taken(&v, false);
    // Looking at the terminal closes nothing.
    let mut seen = term(1, StatusView::Failed);
    seen.looking = true;
    let seen = one(vec![seen, term(2, StatusView::Idle)]);
    h.view(seen.clone());
    h.taken(&seen, false);

    // A notification of the new server with id 7: the first call after all that is its show, not a close, and
    // its click (not the one that waited across the restart) reveals it.
    let mut again = term(1, StatusView::Failed);
    again.looking = true;
    h.view(one(vec![again, term(2, StatusView::NeedsYou)]));
    assert_eq!(notified(&h.next_note()).summary, "t2");
    h.broadcast(&NotificationEvent::Clicked {
        id: 7,
        token: Some("new".into()),
    });
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(2),
            activation_token: Some(
                jetty_protocol::WireToken::try_new("new").expect("a valid token")
            ),
        }
    );
}

#[test]
fn a_restarted_notification_server_is_asked_for_its_capabilities_again() {
    let h = start(Options {
        caps: Some(true),
        ..Options::default()
    });
    h.cap_calls.recv_timeout(WAIT).unwrap();
    h.view(one(vec![term(1, StatusView::Idle)]));
    // The new server renders no markup.
    *h.caps.lock().unwrap() = Some(false);
    h.replace_server(":1.2");
    h.cap_calls.recv_timeout(WAIT).unwrap();
    // The worker has the answer by the time it shows the first notification. A click on that notification is
    // answered only after the loop has taken the worker's results in order (the answer, then the id).
    h.send(program_note(1, "first"));
    h.next_note();
    h.broadcast(&NotificationEvent::Clicked { id: 1, token: None });
    assert!(matches!(h.next_out(), ClientMsg::Reveal { .. }));
    h.send(program_note(1, "a <b>"));
    assert_eq!(notified(&h.next_note()).body, "a <b>\nw");
}

#[test]
fn a_new_server_that_numbers_from_1_again_reveals_only_its_own() {
    let mut h = start(Options {
        caps: Some(false),
        ..Options::default()
    });
    h.cap_calls.recv_timeout(WAIT).unwrap();
    h.view(one(vec![
        term(1, StatusView::Idle),
        term(2, StatusView::Idle),
    ]));
    let a = one(vec![
        term(1, StatusView::NeedsYou),
        term(2, StatusView::Idle),
    ]);
    h.view(a.clone());
    h.taken(&a, false);
    assert_eq!(notified(&h.next_note()).summary, "t1"); // id 1, on screen for t1
    // The server restarts and numbers from 1 again.
    h.next_id.store(0, Ordering::SeqCst);
    h.replace_server(":1.2");
    h.cap_calls.recv_timeout(WAIT).unwrap();
    h.view(one(vec![
        term(1, StatusView::NeedsYou),
        term(2, StatusView::NeedsYou),
    ]));
    assert_eq!(notified(&h.next_note()).summary, "t2"); // id 1 again, for t2
    h.broadcast(&NotificationEvent::Clicked {
        id: 1,
        token: Some("new".into()),
    });
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(2),
            activation_token: Some(
                jetty_protocol::WireToken::try_new("new").expect("a valid token")
            ),
        }
    );
    // At exit both notifications numbered 1 are closed, each at the server that showed it.
    h.server = None;
    assert_eq!(h.ended(), Ended::ServerGone);
    let mut closes: Vec<_> = h.note_calls.try_iter().collect();
    closes.sort_by_key(|c| format!("{c:?}"));
    assert_eq!(
        closes,
        [
            NoteCall::Close(1, ":1.1".into()),
            NoteCall::Close(1, ":1.2".into())
        ]
    );
}

#[test]
fn a_click_buffered_before_the_restart_does_not_replay_into_the_new_id() {
    let h = start(Options {
        caps: Some(false),
        ..Options::default()
    });
    h.cap_calls.recv_timeout(WAIT).unwrap();
    // Nothing is on screen: a click on id 1 waits for its id.
    h.broadcast(&NotificationEvent::Clicked {
        id: 1,
        token: Some("old".into()),
    });
    h.replace_server(":1.2");
    h.cap_calls.recv_timeout(WAIT).unwrap();
    h.view(one(vec![term(1, StatusView::Idle)]));
    let v = one(vec![term(1, StatusView::NeedsYou)]);
    h.view(v.clone());
    h.taken(&v, false);
    assert_eq!(notified(&h.next_note()).summary, "t1"); // the new server's id 1
    h.broadcast(&NotificationEvent::Clicked {
        id: 1,
        token: Some("new".into()),
    });
    // The first message is the new click's: the buffered one did not replay.
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(1),
            activation_token: Some(
                jetty_protocol::WireToken::try_new("new").expect("a valid token")
            ),
        }
    );
}

#[test]
fn a_notification_the_replaced_server_answered_across_a_change_is_not_tracked() {
    let (gate_tx, gate) = unbounded();
    let mut h = start(Options {
        caps: Some(false),
        gate: Some(gate),
        rendezvous: true,
        ..Options::default()
    });
    h.cap_calls.recv_timeout(WAIT).unwrap();
    h.view(one(vec![
        term(1, StatusView::Idle),
        term(2, StatusView::Idle),
    ]));
    let v = one(vec![
        term(1, StatusView::NeedsYou),
        term(2, StatusView::Idle),
    ]);
    h.view(v.clone());
    h.taken(&v, false);
    // The show reached the first server and is held inside `notify`; the server is replaced. The loop took the
    // change when `replace_server` returned, and has handled it once it has taken a view sent after it (a
    // terminal appears). Then the first server's answer (id 1) comes.
    assert_eq!(notified(&h.next_note()).summary, "t1");
    h.replace_server(":1.2");
    let w = one(vec![
        term(1, StatusView::NeedsYou),
        term(2, StatusView::Idle),
        term(3, StatusView::Idle),
    ]);
    h.view(w.clone());
    h.taken(&w, false);
    gate_tx.send(()).unwrap();
    gate_tx.send(()).unwrap();
    h.view(one(vec![
        term(1, StatusView::NeedsYou),
        term(2, StatusView::NeedsYou),
        term(3, StatusView::Idle),
    ]));
    assert_eq!(notified(&h.next_note()).summary, "t2"); // id 2, from the new server
    // A click on the old answer's id (1) reveals nothing, and nothing was closed: the first message is the
    // click on t2's own.
    h.broadcast(&NotificationEvent::Clicked {
        id: 1,
        token: Some("stale".into()),
    });
    h.broadcast(&NotificationEvent::Clicked {
        id: 2,
        token: Some("new".into()),
    });
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(2),
            activation_token: Some(
                jetty_protocol::WireToken::try_new("new").expect("a valid token")
            ),
        }
    );
    // Looking at terminal 1 closes nothing either: its show was never tracked.
    let mut seen = term(1, StatusView::NeedsYou);
    seen.looking = true;
    let seen = one(vec![
        seen,
        term(2, StatusView::NeedsYou),
        term(3, StatusView::Idle),
    ]);
    h.view(seen.clone());
    h.taken(&seen, false);
    assert!(h.note_calls.try_recv().is_err(), "nothing was closed");
    // At exit each notification is closed at the server that showed it: the old answer's id 1 at the old one.
    h.server = None;
    assert_eq!(h.ended(), Ended::ServerGone);
    let mut closes: Vec<_> = h.note_calls.try_iter().collect();
    closes.sort_by_key(|c| format!("{c:?}"));
    assert_eq!(
        closes,
        [
            NoteCall::Close(1, ":1.1".into()),
            NoteCall::Close(2, ":1.2".into())
        ]
    );
}
