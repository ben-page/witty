//! What ends the service loop, and what a program notification shows.

use super::*;

#[test]
fn program_notification_is_shown() {
    let h = start(Options::default());
    h.view(one(vec![term(1, StatusView::Idle)]));
    let mut n = NotificationView::default();
    n.term = tid(1);
    n.title = Some(witty_protocol::WireName::cut("Build"));
    n.body = witty_protocol::WireChars::cut("done <ok>");
    h.send(ServerMsg::TerminalNotification(n));
    let call = h.next_note();
    assert_eq!(notified(&call).summary, "Build");
    // Escaped: until the capabilities say otherwise, the server is assumed to render markup.
    assert_eq!(notified(&call).body, "done &lt;ok&gt;\nw");
}

#[test]
fn bodies_are_plain_for_a_server_without_markup() {
    let (gate_tx, gate) = unbounded();
    let h = start(Options {
        caps: Some(false),
        gate: Some(gate),
        ..Options::default()
    });
    h.view(one(vec![term(1, StatusView::Idle)]));
    let program = |body: &str| {
        let mut n = NotificationView::default();
        n.term = tid(1);
        n.body = witty_protocol::WireChars::cut(body);
        ServerMsg::TerminalNotification(n)
    };
    // The capabilities are asked first, so their answer is back once the first notification is shown.
    h.send(program("first"));
    h.next_note();
    gate_tx.send(()).unwrap();
    h.send(program("a <b>"));
    let call = h.next_note();
    assert_eq!(notified(&call).body, "a <b>\nw");
    gate_tx.send(()).unwrap();
}

#[test]
fn server_gone_ends_the_loop() {
    let mut h = start(Options::default());
    h.server = None;
    assert_eq!(h.ended(), Ended::ServerGone);
}

#[test]
fn window_closed_ends_the_loop() {
    let h = start(Options::default());
    h.send(ServerMsg::WindowClosed);
    assert_eq!(h.ended(), Ended::ServerClosed);
}

#[test]
fn everything_disabled_says_goodbye() {
    let h = start(Options {
        notifier: false,
        tray: false,
        ..Options::default()
    });
    assert_eq!(h.next_out(), ClientMsg::Detach);
    assert_eq!(h.ended(), Ended::Goodbye);
}

#[test]
fn a_lost_bus_ends_the_loop_without_a_goodbye() {
    // A running service: the bus goes, the loop ends, and nothing says goodbye.
    let mut h = start(Options::default());
    h.bus_closed = None;
    assert_eq!(h.ended(), Ended::BusLost);
    assert!(
        h.out.try_recv().is_err(),
        "a Detach would stop the server restarting the helper"
    );

    // Server messages queued when the bus goes: the lost bus still wins, and a queued WindowClosed is not
    // taken for a goodbye.
    let mut h = start(Options::default());
    h.bus_closed = None;
    // The loop may be gone already; either way the first thing it saw was the bus.
    let _ = h.server.as_ref().unwrap().send(ServerMsg::WindowClosed);
    assert_eq!(h.ended(), Ended::BusLost);
    assert!(h.out.try_recv().is_err());

    // The bus and the server gone together: the bus is the one reported (the server is gone either way).
    let mut h = start(Options::default());
    h.bus_closed = None;
    h.server = None;
    assert_eq!(h.ended(), Ended::BusLost);
    assert!(h.out.try_recv().is_err());
}

#[test]
fn settings_reload_applies_to_the_next_view() {
    let h = start(Options::default());
    h.view(one(vec![term(1, StatusView::Idle)]));
    let mut s = NotificationSettings::default();
    s.needs_you = false;
    h.settings.send(s).unwrap();
    h.view(one(vec![term(1, StatusView::NeedsYou)]));
    h.view(one(vec![term(1, StatusView::Failed)]));
    let n = h.next_note();
    assert!(
        notified(&n).body.starts_with("Failed"),
        "Needs you was off: {:?}",
        notified(&n).body
    );
}
