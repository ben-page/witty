//! The connection's flush: what the window queued is written before it exits (#127).

use super::*;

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
