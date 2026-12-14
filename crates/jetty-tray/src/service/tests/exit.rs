//! How the loop exits: what it closes, what it waits for, and its deadline.

use super::*;

/// Two notifications (terminals 1 and 2) on screen; returns once both are shown.
fn two_on_screen(h: &Harness) {
    h.view(one(vec![
        term(1, StatusView::Idle),
        term(2, StatusView::Idle),
    ]));
    let v = one(vec![
        term(1, StatusView::NeedsYou),
        term(2, StatusView::NeedsYou),
    ]);
    h.view(v.clone());
    h.taken(&v, false);
    assert!(matches!(h.next_note(), NoteCall::Notify(_)));
    assert!(matches!(h.next_note(), NoteCall::Notify(_)));
}

#[test]
fn ending_closes_what_is_on_screen_before_returning() {
    // The server is gone.
    let mut h = start(Options::default());
    prime_then(&h, StatusView::NeedsYou);
    assert!(matches!(h.next_note(), NoteCall::Notify(_)));
    h.server = None;
    assert_eq!(h.ended(), Ended::ServerGone);
    assert_eq!(
        h.note_calls.try_recv(),
        Ok(closed(1)),
        "closed before run returned"
    );

    // The server closed the window.
    let h = start(Options::default());
    prime_then(&h, StatusView::NeedsYou);
    assert!(matches!(h.next_note(), NoteCall::Notify(_)));
    h.send(ServerMsg::WindowClosed);
    assert_eq!(h.ended(), Ended::ServerClosed);
    assert_eq!(h.note_calls.try_recv(), Ok(closed(1)));

    // Two terminals.
    let mut h = start(Options::default());
    two_on_screen(&h);
    h.server = None;
    assert_eq!(h.ended(), Ended::ServerGone);
    let mut closes: Vec<_> = h.note_calls.try_iter().collect();
    closes.sort_by_key(|c| format!("{c:?}"));
    assert_eq!(closes, [closed(1), closed(2)]);
}

#[test]
fn a_bus_lost_as_the_loop_takes_an_enable_change_beats_its_goodbye() {
    // The settings turn everything off, and the bus goes after `select!` took that change but before it is
    // handled: the loop reports the lost bus, and nothing says goodbye (#352).
    let h = start(Options {
        close_bus_on_enabled: true,
        ..Options::default()
    });
    h.enabled.send((false, false)).unwrap();
    assert_eq!(h.ended(), Ended::BusLost);
    assert!(
        h.out.try_recv().is_err(),
        "a Detach would stop the server restarting the helper"
    );
}

#[test]
fn a_lost_bus_makes_no_close_calls() {
    let mut h = start(Options::default());
    prime_then(&h, StatusView::NeedsYou);
    assert!(matches!(h.next_note(), NoteCall::Notify(_)));
    h.bus_closed = None;
    assert_eq!(h.ended(), Ended::BusLost);
    assert!(h.note_calls.try_recv().is_err());
}

#[test]
fn a_hung_show_does_not_hold_the_exit_past_its_deadline() {
    let (gate_tx, gate) = unbounded();
    let mut h = start(Options {
        gate: Some(gate),
        exit_wait: Some(Duration::from_millis(100)),
        ..Options::default()
    });
    prime_then(&h, StatusView::NeedsYou);
    assert!(matches!(h.next_note(), NoteCall::Notify(_))); // the server hangs inside this call
    h.server = None;
    assert_eq!(h.ended(), Ended::ServerGone);
    // The server answers at last: the worker closes what it shows, as it does after a retirement.
    gate_tx.send(()).unwrap();
    assert_eq!(h.next_note(), closed(1));
}

#[test]
fn a_goodbye_from_the_settings_closes_what_is_on_screen_before_returning() {
    let h = start(Options::default());
    prime_then(&h, StatusView::NeedsYou);
    assert!(matches!(h.next_note(), NoteCall::Notify(_)));
    h.enabled.send((false, false)).unwrap();
    assert_eq!(h.ended(), Ended::Goodbye);
    assert_eq!(
        h.note_calls.try_recv(),
        Ok(closed(1)),
        "closed before run returned"
    );
}

#[test]
fn a_goodbye_from_the_settings_waits_for_the_notification_worker() {
    // The server hangs inside a show: the worker cannot end, so the wait for it runs its whole deadline.
    let wait = Duration::from_millis(100);
    let (gate_tx, gate) = unbounded();
    let h = start(Options {
        gate: Some(gate),
        exit_wait: Some(wait),
        ..Options::default()
    });
    prime_then(&h, StatusView::NeedsYou);
    assert!(matches!(h.next_note(), NoteCall::Notify(_)));
    let sent = Instant::now();
    h.enabled.send((false, false)).unwrap();
    assert_eq!(h.ended(), Ended::Goodbye);
    assert!(sent.elapsed() >= wait, "returned without waiting");
    gate_tx.send(()).unwrap();
    assert_eq!(h.next_note(), closed(1));
}

#[test]
fn a_capabilities_answer_from_the_old_server_is_dropped() {
    let (cap_tx, cap_gate) = unbounded();
    let h = start(Options {
        caps: Some(false),
        cap_gate: Some(cap_gate),
        rendezvous: true,
        ..Options::default()
    });
    // The read at start is held: the old server will answer "no markup".
    h.cap_calls.recv_timeout(WAIT).unwrap();
    // The server changes; the loop has handled the change once it has taken a view sent after it.
    h.replace_server(":1.2");
    let v = one(vec![term(1, StatusView::Idle)]);
    h.view(v.clone());
    h.taken(&v, false);
    // The old server's answer comes after the change. Once the read the change asked for has started, that
    // answer is the loop's to take; the new server never answers.
    cap_tx.send(()).unwrap();
    h.cap_calls.recv_timeout(WAIT).unwrap();
    *h.caps.lock().unwrap() = None;
    h.send(program_note(1, "a <b>"));
    // The change's read and the one before the show fail.
    cap_tx.send(()).unwrap();
    cap_tx.send(()).unwrap();
    assert_eq!(
        notified(&h.next_note()).body,
        "a &lt;b&gt;\nw",
        "escaped: markup is assumed until the new server answers"
    );
}

#[test]
fn a_client_started_again_assumes_markup_until_it_answers() {
    let h = start(Options {
        caps: Some(false),
        ..Options::default()
    });
    h.view(one(vec![term(1, StatusView::Idle)]));
    // The capabilities ("no markup") are read before this show, so the loop has them by the switch off.
    h.send(program_note(1, "first"));
    h.next_note();
    *h.caps.lock().unwrap() = None;
    h.enabled.send((false, true)).unwrap();
    assert_eq!(h.next_note(), closed(1));
    h.enabled.send((true, true)).unwrap();
    h.send(program_note(1, "a <b>"));
    assert_eq!(
        notified(&h.next_note()).body,
        "a &lt;b&gt;\nw",
        "escaped: the new client has not answered"
    );
}

#[test]
fn a_client_retired_by_a_switch_off_reaches_the_loop_with_nothing() {
    let (close_tx, close_gate) = unbounded();
    let h = start(Options {
        close_gate: Some(close_gate),
        ..Options::default()
    });
    prime_then(&h, StatusView::NeedsYou);
    assert!(matches!(h.next_note(), NoteCall::Notify(_)));
    // Switched off: the old client closes id 1 against a slow server, and lives until that call ends.
    h.enabled.send((false, true)).unwrap();
    assert_eq!(h.next_note(), closed(1));
    // Switched on: the new client shows the next notification (the switch on applies before the view).
    h.enabled.send((true, true)).unwrap();
    h.view(one(vec![term(1, StatusView::Failed)]));
    assert!(matches!(h.next_note(), NoteCall::Notify(_)));
    // Each click reveals once.
    for token in ["a", "b"] {
        h.broadcast(&NotificationEvent::Clicked {
            id: 1,
            token: Some(token.into()),
        });
    }
    for token in ["a", "b"] {
        assert_eq!(
            h.next_out(),
            ClientMsg::Reveal {
                term: tid(1),
                activation_token: Some(
                    jetty_protocol::WireToken::try_new(token).expect("a valid token")
                ),
            }
        );
    }
    close_tx.send(()).unwrap();
}

#[test]
fn the_exit_waits_for_a_worker_retired_by_a_switch_off() {
    let wait = Duration::from_millis(100);
    let (close_tx, close_gate) = unbounded();
    let mut h = start(Options {
        close_gate: Some(close_gate),
        exit_wait: Some(wait),
        ..Options::default()
    });
    two_on_screen(&h);
    // Switched off: one close is held by a slow server, the other queued behind it.
    h.enabled.send((false, true)).unwrap();
    assert!(matches!(h.next_note(), NoteCall::Close(..)));
    let sent = Instant::now();
    h.server = None;
    assert_eq!(h.ended(), Ended::ServerGone);
    assert!(
        sent.elapsed() >= wait,
        "returned without waiting for the retired worker"
    );
    close_tx.send(()).unwrap();
    assert!(matches!(h.next_note(), NoteCall::Close(..)));
}

#[test]
fn a_worker_result_taken_with_a_settings_goodbye_is_still_closed() {
    // A show's answer and a switch-off are both ready at one `select!`, which picks one at random: in 40 runs
    // the order that once dropped the answer (8d7e4f0) is missed with probability 2^-40.
    for _ in 0..40 {
        answer_and_goodbye_together();
    }
}

/// The loop is held in a launch while a show is answered (id 1) and both settings are switched off; when it
/// goes on, the answer and the switch-off are ready together. The id is closed before the loop returns.
fn answer_and_goodbye_together() {
    let (gate_tx, gate) = unbounded();
    let (entered_tx, entered) = unbounded();
    let (release_tx, release) = unbounded();
    let h = start(Options {
        gate: Some(gate),
        park: Some((entered_tx, release)),
        ..Options::default()
    });
    two_shows_in_flight(&h);
    h.send(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(1),
    });
    entered.recv_timeout(WAIT).unwrap();
    // t1's show is answered; once t2's has started, t1's answer waits in the loop's channel.
    gate_tx.send(()).unwrap();
    assert!(matches!(h.next_note(), NoteCall::Notify(_)));
    h.enabled.send((false, false)).unwrap();
    release_tx.send(()).unwrap();
    gate_tx.send(()).unwrap();
    assert_eq!(h.ended(), Ended::Goodbye);
    let calls: Vec<_> = h.note_calls.try_iter().collect();
    assert!(calls.contains(&closed(1)), "{calls:?}");
}

/// Shows for terminals 1 and 2 are decided; returns once t1's is held inside `notify`, t2's queued behind it.
fn two_shows_in_flight(h: &Harness) {
    h.view(one(vec![
        term(1, StatusView::Idle),
        term(2, StatusView::Idle),
    ]));
    h.view(one(vec![
        term(1, StatusView::NeedsYou),
        term(2, StatusView::NeedsYou),
    ]));
    assert!(matches!(h.next_note(), NoteCall::Notify(_)));
}
