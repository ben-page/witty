//! How a connection ends, and the order of what it delivers.

use super::*;

#[test]
fn window_closed_is_not_server_gone() {
    let (fake, server) = scripted(vec![
        Ok(welcome()),
        Ok(notice("bye")),
        Ok(ServerMsg::WindowClosed),
        eof(),
    ]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Closed", |s| *s == ConnState::Closed);
    // The reader is done: the end of stream after `WindowClosed` changed nothing.
    server.reader_done();
    assert_eq!(c.state(), ConnState::Closed);
    // Messages before WindowClosed were delivered, then the end.
    assert_eq!(
        c.try_iter().collect::<Vec<_>>(),
        vec![
            Incoming::Msg(notice("bye")),
            Incoming::End(ConnState::Closed)
        ]
    );
}

/// Everything the connection hands up until its end, which is last: once
/// the reader returned, nothing follows it.
fn until_end(c: &Connection, server: &Server) -> Vec<Incoming> {
    let deadline = Instant::now() + LIVENESS;
    let mut got = Vec::new();
    while !matches!(got.last(), Some(Incoming::End(_))) {
        match c.incoming.recv_deadline(deadline) {
            Ok(item) => got.push(item),
            Err(e) => panic!("no end after {got:?} ({e}); state {:?}", c.state()),
        }
    }
    server.reader_done();
    let after: Vec<Incoming> = c.try_iter().collect();
    assert!(after.is_empty(), "after the end: {after:?}");
    got
}

/// The end is the last item handed up, after every message the reader took
/// before it, however the connection ends.
#[test]
fn the_end_state_follows_every_message_before_it() {
    let open_window = ServerMsg::OpenWindow {
        workspace: 7.into(),
    };
    let mut bad = jetty_protocol::TermUpdate::default();
    bad.cols = 0;
    bad.rows = 24;
    let refusal = ServerMsg::Incompatible {
        server_proto: PROTO_VERSION + 1,
        server_version: "9.9.9".into(),
    };
    let cases: Vec<(&str, Vec<Step>, Vec<Incoming>)> = vec![
        (
            "WindowClosed straight after OpenWindow",
            vec![
                Ok(welcome()),
                Ok(open_window.clone()),
                Ok(ServerMsg::WindowClosed),
                Ok(notice("after")),
            ],
            vec![
                Incoming::Msg(open_window.clone()),
                Incoming::End(ConnState::Closed),
            ],
        ),
        (
            "a bad message after a good one",
            vec![
                Ok(welcome()),
                Ok(notice("good")),
                Ok(ServerMsg::TermUpdate(bad)),
                Ok(notice("after")),
            ],
            vec![
                Incoming::Msg(notice("good")),
                Incoming::End(ConnState::ServerGone),
            ],
        ),
        (
            "end of stream",
            vec![Ok(welcome()), Ok(notice("last")), eof()],
            vec![
                Incoming::Msg(notice("last")),
                Incoming::End(ConnState::ServerGone),
            ],
        ),
        (
            "HandedOff",
            vec![Ok(welcome()), Ok(notice("first")), Ok(ServerMsg::HandedOff)],
            vec![
                Incoming::Msg(notice("first")),
                Incoming::End(ConnState::HandedOff),
            ],
        ),
        (
            "a refused handshake",
            vec![Ok(refusal), eof()],
            vec![Incoming::End(ConnState::Incompatible {
                server_version: "9.9.9".into(),
                server_proto: PROTO_VERSION + 1,
            })],
        ),
    ];
    for (what, script, want) in cases {
        let (fake, server) = scripted(script);
        let (c, _woken) = open(fake);
        assert_eq!(until_end(&c, &server), want, "{what}");
    }

    // A write error before WindowClosed: the end is still the server's, after what came first.
    let (mut fake, server) = scripted(vec![Ok(welcome()), Ok(notice("first"))]);
    fake.sends_ok = 2;
    let (c, _woken) = open(fake);
    c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    server.wait("the writer's send fails", |s| {
        matches!(s, Seen::SendFailed).then_some(())
    });
    server.push(Ok(ServerMsg::WindowClosed));
    assert_eq!(
        until_end(&c, &server),
        [
            Incoming::Msg(notice("first")),
            Incoming::End(ConnState::Closed)
        ],
        "a write error before WindowClosed"
    );
}

/// `Exiting` is the connection's flag, never a message for the window: the window asks
/// [`Connection::server_exiting`] once its connection ends.
#[test]
fn exiting_is_kept_and_not_handed_to_the_window() {
    let (fake, server) = scripted(vec![
        Ok(welcome()),
        Ok(ServerMsg::Exiting),
        Ok(ServerMsg::WindowClosed),
    ]);
    let (c, _woken) = open(fake);
    assert_eq!(
        until_end(&c, &server),
        [Incoming::End(ConnState::Closed)],
        "Exiting is not handed to the window"
    );
    assert!(c.server_exiting(), "the flag is kept");

    // `Exiting` alone ends nothing: the connection stays ready, the flag set.
    let (fake, _server) = scripted(vec![
        Ok(welcome()),
        Ok(ServerMsg::Exiting),
        Ok(notice("after")),
    ]);
    let (c, woken) = open(fake);
    assert_eq!(woken.next_msg(&c), notice("after"), "the next message");
    assert_eq!(c.state(), ConnState::Ready);
    assert!(c.server_exiting());

    // A connection the server never said it exits over reads false.
    let (fake, server) = scripted(vec![
        Ok(welcome()),
        Ok(notice("bye")),
        Ok(ServerMsg::WindowClosed),
    ]);
    let (c, _woken) = open(fake);
    assert_eq!(
        until_end(&c, &server),
        [
            Incoming::Msg(notice("bye")),
            Incoming::End(ConnState::Closed)
        ]
    );
    assert!(!c.server_exiting(), "no Exiting, no flag");
}

#[test]
fn write_error_does_not_preempt_window_closed() {
    // The server wrote WindowClosed and hung up; our send (after the
    // handshake's two) hits a broken pipe before the reader gets to the
    // buffered message.
    let (mut fake, server) = scripted(vec![Ok(welcome())]);
    fake.sends_ok = 2;
    let (c, woken) = open(fake);
    c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    server.wait("the writer's send fails", |s| {
        matches!(s, Seen::SendFailed).then_some(())
    });
    assert_ne!(c.state(), ConnState::ServerGone, "writer must not classify");
    server.push(Ok(ServerMsg::WindowClosed));
    woken.wait_for(&c, "Closed", |s| *s == ConnState::Closed);
}

#[test]
fn write_error_then_eof_is_server_gone() {
    let (mut fake, _server) = scripted(vec![Ok(welcome()), eof()]);
    fake.sends_ok = 0;
    let (c, woken) = open(fake);
    woken.wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
}

#[test]
fn invalid_server_message_is_server_gone() {
    let mut bad = jetty_protocol::TermUpdate::default();
    bad.cols = 0;
    bad.rows = 24;
    let (fake, _server) = scripted(vec![
        Ok(welcome()),
        Ok(ServerMsg::TermUpdate(bad)),
        Ok(notice("after")),
    ]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
    // Nothing from or after the invalid message reaches the UI: only the end.
    assert_eq!(
        c.try_iter().collect::<Vec<_>>(),
        [Incoming::End(ConnState::ServerGone)]
    );
}

#[test]
fn a_bad_message_closes_the_transport_and_ends_sends() {
    let mut bad = jetty_protocol::TermUpdate::default();
    bad.cols = 0;
    bad.rows = 24;
    let unsupported = ServerMsg::Welcome {
        proto: u32::MAX,
        server_version: "9".into(),
    };
    let decode_error = || Err(io::Error::new(io::ErrorKind::InvalidData, "undecodable"));
    let cases: Vec<(&str, Step)> = vec![
        ("invalid message", Ok(ServerMsg::TermUpdate(bad))),
        ("unsupported welcome", Ok(unsupported)),
        ("decode error", decode_error()),
    ];
    for (what, ending) in cases {
        let (fake, server) = scripted(vec![ending]);
        let (c, woken) = open(fake);
        // Queued while connecting, or dropped once the reader ended: never
        // written either way.
        c.send(ClientMsg::Pace { refresh_hz: 30.0 });
        woken.wait_for(&c, what, |s| {
            !matches!(s, ConnState::Connecting | ConnState::Ready)
        });
        // The reader closed the transport, and both threads let go of it.
        let seen = server.until_released();
        let closes = seen.iter().filter(|s| matches!(s, Seen::Closed)).count();
        assert_eq!(closes, 1, "{what}: {seen:?}");
        c.send(ClientMsg::Pace { refresh_hz: 60.0 });
        // The handshake wrote `Hello` and read the refused answer, so no `Attach`;
        // nothing queued, before or after the end, is written.
        let sent: Vec<&ClientMsg> = seen
            .iter()
            .filter_map(|s| if let Seen::Sent(m) = s { Some(m) } else { None })
            .collect();
        assert!(
            matches!(sent.as_slice(), [ClientMsg::Hello { .. }]),
            "{what}: nothing after the end is written; sent {sent:?}"
        );
    }
}

#[test]
fn a_pair_that_ended_takes_no_message_and_no_welcome() {
    // As the reader does: it stops at the end, so nothing after it
    // reaches the window, and a known end is never undone.
    let notice = |t: &str| ServerMsg::Notice {
        text: jetty_protocol::WireText::try_new(t).unwrap(),
    };
    let (c, peer) = Connection::pair();
    peer.ready(PROTO_VERSION);
    peer.deliver(notice("before"));
    peer.end(ConnState::ServerGone);
    peer.deliver(notice("after"));
    peer.ready(PROTO_VERSION);
    assert_eq!(c.state(), ConnState::ServerGone);
    let got: Vec<_> = c.try_iter().collect();
    assert_eq!(
        got,
        [
            Incoming::Msg(notice("before")),
            Incoming::End(ConnState::ServerGone)
        ]
    );
    // `WindowClosed` ends it in-band: what follows is dropped too.
    let (c, peer) = Connection::pair();
    peer.ready(PROTO_VERSION);
    peer.deliver(ServerMsg::WindowClosed);
    peer.deliver(notice("after"));
    assert_eq!(c.state(), ConnState::Closed);
    assert_eq!(
        c.try_iter().collect::<Vec<_>>(),
        [Incoming::End(ConnState::Closed)]
    );
}

#[test]
fn a_send_while_ready_is_written() {
    let (fake, server) = scripted(vec![Ok(welcome())]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    server.wait("the send reaches the transport", |s| {
        matches!(s, Seen::Sent(m) if m == ClientMsg::Pace { refresh_hz: 60.0 }).then_some(())
    });
}

#[test]
fn messages_arrive_in_order_and_each_requests_a_repaint() {
    let (fake, _server) = scripted(vec![Ok(welcome()), Ok(notice("one")), Ok(notice("two"))]);
    let count = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&count);
    let (wake, woken) = woken();
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        Box::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            wake();
        }),
    )
    .unwrap();
    let got = vec![woken.next_msg(&c), woken.next_msg(&c)];
    assert_eq!(got, vec![notice("one"), notice("two")]);
    // The repaint for a message follows its delivery: wait for the third.
    woken.until("welcome and two messages", || {
        count.load(Ordering::SeqCst) >= 3
    });
}

#[test]
fn send_does_not_block_on_a_slow_transport() {
    let (mut fake, server) = scripted(vec![Ok(welcome())]);
    let gate = Arc::new(Gate::default());
    // `Hello` and `Attach` go through; every later send waits for the gate.
    fake.send_gate = Some((2, Arc::clone(&gate)));
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    server.wait("the writer waits in the transport", |s| {
        matches!(s, Seen::SendWaiting).then_some(())
    });
    // The sends run on a thread of their own, so one that blocks fails the
    // test instead of hanging it.
    let (done_tx, done) = bounded(1);
    thread::spawn(move || {
        for _ in 0..20 {
            c.send(ClientMsg::Pace { refresh_hz: 60.0 });
        }
        let _ = done_tx.send(c);
    });
    let c = done
        .recv_deadline(Instant::now() + LIVENESS)
        .expect("send blocked while the transport's send waits");
    gate.open();
    drop(c);
}

#[test]
fn dropping_the_connection_stops_the_threads() {
    let (fake, server) = scripted(vec![]);
    let (c, _woken) = open(fake);
    drop(c);
    server.until_released();
}

// A flush: what the window queued is written before it exits (#127).

/// A connection over a fake whose sends after the handshake's (`Hello`, `Attach`) wait at the returned gate.
fn gated(script: Vec<Step>) -> (Fake, Server, Arc<Gate>) {
    let (mut fake, server) = scripted(script);
    let gate = Arc::new(Gate::default());
    fake.send_gate = Some((2, Arc::clone(&gate)));
    (fake, server, gate)
}

/// Runs `c.flush(bound)` on a thread of its own; the receiver gets its answer, and the connection back.
fn flush_on_a_thread(c: Connection, bound: Duration) -> Receiver<(bool, Connection)> {
    let (done_tx, done) = bounded(1);
    thread::spawn(move || {
        let flushed = c.flush(bound);
        let _ = done_tx.send((flushed, c));
    });
    done
}

/// Whether the fake has already seen `msg` sent: what it logged so far, taken without waiting.
fn already_sent(server: &Server, msg: &ClientMsg) -> bool {
    server
        .log
        .try_iter()
        .any(|s| matches!(s, Seen::Sent(m) if m == *msg))
}

#[test]
fn flush_returns_once_what_was_queued_is_written() {
    let (fake, server, gate) = gated(vec![Ok(welcome())]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    assert!(c.send(ClientMsg::Detach));
    let done = flush_on_a_thread(c, LIVENESS);
    server.wait("the Detach waits in the transport", |s| {
        matches!(s, Seen::SendWaiting).then_some(())
    });
    assert!(
        done.is_empty(),
        "the flush returned while the Detach waits unwritten"
    );
    gate.open();
    let (flushed, _c) = done
        .recv_deadline(Instant::now() + LIVENESS)
        .expect("the flush returns once the gate opens");
    assert!(flushed, "everything queued was written");
    assert!(
        already_sent(&server, &ClientMsg::Detach),
        "the Detach was written before the flush returned"
    );
}

/// A flush queued before `Welcome` waits: the writer holds no sending half yet. Once `Welcome` arrives it answers
/// after `Attach` and the message queued ahead of it. The marker goes straight onto the writer's queue, behind the
/// `Detach`, so both wait there before the writer takes either: a writer that answered a marker as it took it, ahead
/// of the writes before it, answers while the `Detach` waits at the gate.
#[test]
fn a_flush_before_welcome_waits_for_attach_and_what_was_queued() {
    let (fake, server, gate) = gated(vec![]);
    let (c, woken) = open(fake);
    assert!(c.send(ClientMsg::Detach));
    let (ack, acked) = bounded(1);
    c.out.send(Out::Flush(ack)).expect("the writer's queue");
    assert!(matches!(server.next(), Seen::Sent(ClientMsg::Hello { .. })));
    assert!(acked.is_empty(), "answered before Welcome");
    server.push(Ok(welcome()));
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    let after: Vec<Seen> = (0..3).map(|_| server.next()).collect();
    assert!(
        matches!(
            after.as_slice(),
            [
                Seen::Gave(ServerMsg::Welcome { .. }),
                Seen::Sent(ClientMsg::Attach { .. }),
                Seen::SendWaiting
            ]
        ),
        "{after:?}"
    );
    assert!(
        acked.is_empty(),
        "answered while the Detach waits unwritten"
    );
    gate.open();
    acked
        .recv_deadline(Instant::now() + LIVENESS)
        .expect("the marker is answered once the Detach is written");
    assert!(
        already_sent(&server, &ClientMsg::Detach),
        "the Detach was written before the answer"
    );

    // The same through `flush`, queued before `Welcome`.
    let (fake, server, gate) = gated(vec![]);
    let (c, woken) = open(fake);
    assert!(c.send(ClientMsg::Detach));
    let done = flush_on_a_thread(c, LIVENESS);
    assert!(matches!(server.next(), Seen::Sent(ClientMsg::Hello { .. })));
    assert!(done.is_empty(), "the flush returned before Welcome");
    server.push(Ok(welcome()));
    server.wait("the Detach waits in the transport", |s| {
        matches!(s, Seen::SendWaiting).then_some(())
    });
    gate.open();
    let (flushed, c) = done
        .recv_deadline(Instant::now() + LIVENESS)
        .expect("the flush returns once the gate opens");
    assert!(flushed);
    assert!(already_sent(&server, &ClientMsg::Detach));
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
}

/// A handshake that failed leaves no writer: a flush says so at once, not at its bound.
#[test]
fn a_flush_after_a_failed_handshake_is_false_at_once() {
    let (fake, server) = scripted(vec![eof()]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
    let start = Instant::now();
    let done = flush_on_a_thread(c, LIVENESS);
    let (flushed, _c) = done
        .recv_deadline(Instant::now() + LIVENESS)
        .expect("the flush returns");
    assert!(!flushed, "nothing was written");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "not at once: {:?}",
        start.elapsed()
    );
    server.until_released();
}

#[test]
fn a_flush_that_cannot_finish_is_false_at_its_bound() {
    let (fake, server, gate) = gated(vec![Ok(welcome())]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    assert!(c.send(ClientMsg::Detach));
    server.wait("the Detach waits in the transport", |s| {
        matches!(s, Seen::SendWaiting).then_some(())
    });
    assert!(
        !c.flush(Duration::from_millis(100)),
        "the gate never opened"
    );
    // Lets the writer go, so the connection's threads end.
    gate.open();
}

#[test]
fn two_flushes_in_a_row_both_return_true() {
    let (fake, server) = scripted(vec![Ok(welcome())]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    assert!(c.send(ClientMsg::Pace { refresh_hz: 60.0 }));
    assert!(c.flush(LIVENESS), "the first");
    assert!(already_sent(&server, &ClientMsg::Pace { refresh_hz: 60.0 }));
    assert!(c.send(ClientMsg::Detach));
    assert!(c.flush(LIVENESS), "the second");
    assert!(already_sent(&server, &ClientMsg::Detach));
}

/// A pair has no writer: its peer reads the queue, so a flush has nothing to wait for. The peer sees the messages
/// only.
#[test]
fn a_pair_flushes_at_once_and_its_peer_sees_messages_only() {
    let (c, peer) = Connection::pair();
    peer.ready(PROTO_VERSION);
    assert!(c.send(ClientMsg::Detach));
    assert!(c.flush(LIVENESS));
    assert_eq!(peer.sent(), [ClientMsg::Detach]);
}
