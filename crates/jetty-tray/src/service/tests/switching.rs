//! Switching the tray and the notifications on and off while the loop runs.

use super::*;

#[test]
fn tray_off_drops_the_icon() {
    let h = start(Options::default());
    let v = one(vec![term(1, StatusView::Idle)]);
    h.view(v.clone());
    h.taken(&v, false);
    h.enabled.send((true, false)).unwrap();
    assert_eq!(h.next_icon(), IconCall::Dropped);
    // Without an icon a view no longer reaches the tray; the notifications go on.
    h.view(one(vec![term(1, StatusView::NeedsYou)]));
    h.send(ServerMsg::WindowClosed);
    h.ended();
    assert!(h.icon_calls.try_recv().is_err(), "nothing after the drop");
}

#[test]
fn tray_on_starts_one_and_pushes_the_current_model() {
    let h = start(Options {
        tray: false,
        ..Options::default()
    });
    let v = one(vec![term(1, StatusView::NeedsYou)]);
    h.view(v.clone());
    h.enabled.send((true, true)).unwrap();
    h.taken(&v, false);
    // Already on: no second icon.
    h.enabled.send((true, true)).unwrap();
    let v2 = one(vec![term(1, StatusView::Idle)]);
    h.view(v2.clone());
    h.taken(&v2, false);
    assert_eq!(h.tray_starts.load(Ordering::SeqCst), 1);
}

#[test]
fn both_off_says_goodbye() {
    let h = start(Options::default());
    h.enabled.send((false, false)).unwrap();
    assert_eq!(h.next_out(), ClientMsg::Detach);
    h.ended();
}

#[test]
fn notifications_on_starts_the_client() {
    let h = start(Options {
        notifier: false,
        ..Options::default()
    });
    h.view(one(vec![term(1, StatusView::Idle)]));
    h.enabled.send((true, true)).unwrap();
    let mut n = NotificationView::default();
    n.term = tid(1);
    n.title = Some(jetty_protocol::WireName::cut("Build"));
    n.body = jetty_protocol::WireChars::cut("done");
    h.send(ServerMsg::TerminalNotification(n));
    assert_eq!(notified(&h.next_note()).summary, "Build");
    assert_eq!(h.note_starts.load(Ordering::SeqCst), 1);
}

#[test]
fn switching_notifications_on_shows_nothing_for_changes_made_while_off() {
    let h = start(Options::default());
    // t1 changes and changes back; t2 is in Needs you before and after; t3 and t4 do not exist yet.
    let first = one(vec![
        term(1, StatusView::Idle),
        term(2, StatusView::NeedsYou),
    ]);
    h.view(first.clone());
    h.taken(&first, false);
    h.enabled.send((false, true)).unwrap();
    let off = one(vec![
        term(1, StatusView::Failed),
        term(2, StatusView::NeedsYou),
        term(3, StatusView::NeedsYou),
    ]);
    h.view(off.clone());
    h.taken(&off, false);
    h.send(program_note(2, "while off"));
    let back = one(vec![
        term(1, StatusView::Idle),
        term(2, StatusView::NeedsYou),
        term(3, StatusView::NeedsYou),
        term(4, StatusView::Idle),
    ]);
    h.view(back.clone());
    h.taken(&back, false);
    h.enabled.send((true, true)).unwrap();
    // The first notification after switching on is for what changes after it: nothing came before it.
    let on = one(vec![
        term(1, StatusView::Idle),
        term(2, StatusView::NeedsYou),
        term(3, StatusView::NeedsYou),
        term(4, StatusView::Failed),
    ]);
    h.view(on.clone());
    h.taken(&on, false);
    assert_eq!(notified(&h.next_note()).summary, "t4");
}

#[test]
fn a_show_in_flight_at_switch_off_is_closed_and_the_next_one_stays() {
    in_flight_at_switch_off(false);
    in_flight_at_switch_off(true);
}

/// Two shows for one terminal are in flight when notifications are switched off; the server answers before
/// (`after_on` false) or after they are switched on again.
fn in_flight_at_switch_off(after_on: bool) {
    let (gate_tx, gate) = unbounded();
    let h = start(Options {
        gate: Some(gate),
        ..Options::default()
    });
    let first = one(vec![term(1, StatusView::Idle)]);
    h.view(first.clone());
    h.taken(&first, false);
    // The first is held inside `notify`, the second is queued behind it.
    let v = one(vec![term(1, StatusView::NeedsYou)]);
    h.view(v.clone());
    h.next_note();
    h.send(program_note(1, "second"));
    h.taken(&v, false);
    h.enabled.send((false, true)).unwrap();
    let idle = one(vec![term(1, StatusView::Idle)]);
    h.view(idle.clone());
    h.taken(&idle, false);
    if after_on {
        h.enabled.send((true, true)).unwrap();
        // The loop has taken the switch on once it has taken this view (Working notifies nobody).
        let working = one(vec![term(1, StatusView::Working)]);
        h.view(working.clone());
        h.taken(&working, false);
    }
    gate_tx.send(()).unwrap();
    // The retired worker never makes the second show, so it may have ended (and dropped the gate) already.
    let _ = gate_tx.send(());
    assert_eq!(
        h.next_note(),
        closed(1),
        "closed although the switch off came first"
    );
    if !after_on {
        h.enabled.send((true, true)).unwrap();
    }
    let v = one(vec![term(1, StatusView::Failed)]);
    h.view(v.clone());
    assert_eq!(notified(&h.next_note()).summary, "t1");
    // The service knows it: a click on it reveals the terminal.
    h.broadcast(&NotificationEvent::Clicked { id: 1, token: None });
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(1),
            activation_token: None,
        }
    );
}

#[test]
fn shows_decided_without_a_client_doom_nothing_later() {
    let h = start(Options {
        notifier: false,
        ..Options::default()
    });
    let first = one(vec![term(1, StatusView::Idle)]);
    h.view(first.clone());
    h.taken(&first, false);
    // Decided while there is no client: settled as failed.
    let v = one(vec![term(1, StatusView::NeedsYou)]);
    h.view(v.clone());
    h.taken(&v, false);
    h.send(program_note(1, "nobody to show it"));
    // Looked at, then a new event, after the client starts.
    let seen = {
        let mut t = term(1, StatusView::Failed);
        t.looking = true;
        one(vec![t])
    };
    h.view(seen.clone());
    h.taken(&seen, false);
    h.enabled.send((true, true)).unwrap();
    let away = one(vec![term(1, StatusView::NeedsYou)]);
    h.view(away.clone());
    h.taken(&away, false);
    h.view(one(vec![term(1, StatusView::Done)]));
    assert_eq!(notified(&h.next_note()).summary, "t1");
    h.broadcast(&NotificationEvent::Clicked { id: 1, token: None });
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(1),
            activation_token: None,
        }
    );
}
