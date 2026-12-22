use super::test_support::{Terminal, fixture, lock};
use super::*;
use crate::client::{QueueBudget, outbox};
use crate::term_op::TermAct;
use crossbeam_channel::{bounded, unbounded};
use witty_platform::{accept, connect_at, listen_at, set_read_timeout};
use witty_protocol::{FrameReader, TermUpdate};

#[test]
fn oversized_selected_text_is_answered_with_an_empty_one() {
    let mut sent: Vec<String> = Vec::new();
    let big = ServerMsg::SelectedText {
        text: witty_protocol::WireText::cut("x".repeat(10)),
    };
    write_or_drop_with(&big, &mut |m| {
        let ServerMsg::SelectedText { text } = m else {
            return Ok(());
        };
        if text.len() > 3 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        sent.push(text.to_string());
        Ok(())
    })
    .expect("dropped, not an error");
    assert_eq!(sent, vec![String::new()]);
}

#[test]
fn queued_messages_are_written_while_waiting_for_a_terminal_lock() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = listen_at(&path).expect("listen");
    let peer = connect_at(&path).expect("connect");
    set_read_timeout(&peer, Some(Duration::from_secs(5))).expect("timeout");
    let mut stream = SharedStream::new(accept(&listener).expect("accept"));

    let state = SharedTerm::new(TermState::new(80, 24, 0));
    let (out_tx, inbox) = outbox(QueueBudget::default());
    assert!(out_tx.show(Vec::new()));
    assert!(out_tx.msg(ServerMsg::notice("hi")));
    let (locked_tx, locked_rx) = bounded(0);
    let (release_tx, release_rx) = bounded::<()>(0);
    let mut deferred = Vec::new();
    let mut line = Line::new();

    std::thread::scope(|s| {
        // Stands in for a PTY reader holding the lock through a long batch.
        s.spawn(|| {
            let _guard = lock(&state);
            locked_tx.send(()).expect("signal locked");
            release_rx.recv().expect("wait for release");
        });
        locked_rx.recv().expect("lock taken");
        let waiter = s.spawn(|| {
            lock_responsive(&state, &mut stream, &inbox, &mut deferred, &mut line, None)
                .is_ok_and(|g| g.is_some())
        });
        // The Notice must arrive while the lock is still held elsewhere.
        // Release before asserting so a regression fails, not hangs.
        let got = FrameReader::new(&peer).read_msg::<ServerMsg>();
        release_tx.send(()).expect("release");
        assert!(waiter.join().expect("waiter"));
        match got {
            Ok(Some(ServerMsg::Notice { text })) => assert_eq!(text, "hi"),
            other => panic!("expected the queued Notice while locked, got {other:?}"),
        }
    });
    assert_eq!(deferred.len(), 1, "Show is deferred, not applied mid-push");
    // Each item taken from the queue is uncounted, the deferred Show at its take.
    assert_eq!(inbox.latest.queued_msgs(), 0, "messages drift");
    assert_eq!(inbox.latest.queued_bytes(), 0, "bytes drift");
}

/// A `Show` the session takes as an event is uncounted, so a window that
/// changes what it shows many times is never over its budget for it.
#[test]
fn a_show_taken_as_an_event_is_uncounted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = listen_at(&path).expect("listen");
    let _peer = connect_at(&path).expect("connect");
    let stream = SharedStream::new(accept(&listener).expect("accept"));
    let (out, inbox) = outbox(QueueBudget::default());
    let (_ctl_tx, ctl_rx) = bounded(1);
    let (wake_tx, wake_rx) = bounded(1);
    let mut session = Session::new(
        WindowId::from(1),
        stream,
        inbox,
        ctl_rx,
        wake_rx,
        Arc::new(ClientDamage::new(wake_tx)),
        Instant::now(),
        Arc::new(KeyStamps::new(false)),
        unbounded().0,
    );
    let t = TerminalId::from(4);
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    assert!(out.show(vec![Shown { id: t, state }]));
    assert_eq!(session.out.latest.queued_msgs(), 1, "counted while queued");
    let event = session.next_event(Some(Duration::ZERO));
    assert!(matches!(event, Event::Out(Ok(Outgoing::Show(_)))));
    assert!(session.handle(event).expect("handled"));
    assert!(session.visible.iter().any(|v| v.id == t), "shown");
    assert_eq!(session.out.latest.queued_msgs(), 0, "messages drift");
    assert_eq!(session.out.latest.queued_bytes(), 0, "bytes drift");
}

/// A session on a connected socket that never carries a byte (the peer, the
/// folder and the outbox are dropped on return), with the router's inbox.
fn bare_session() -> (Session, crossbeam_channel::Receiver<RouterMsg>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = listen_at(&path).expect("listen");
    let _peer = connect_at(&path).expect("connect");
    let stream = SharedStream::new(accept(&listener).expect("accept"));
    let (_out, inbox) = outbox(QueueBudget::default());
    let (_ctl_tx, ctl_rx) = bounded(1);
    let (wake_tx, wake_rx) = bounded(1);
    let (router_tx, router_rx) = unbounded();
    let session = Session::new(
        WindowId::from(1),
        stream,
        inbox,
        ctl_rx,
        wake_rx,
        Arc::new(ClientDamage::new(wake_tx)),
        Instant::now(),
        Arc::new(KeyStamps::new(false)),
        router_tx,
    );
    (session, router_rx)
}

/// The router drops a terminal's handle, then tells every session it
/// exited: the session forgets the id, so its list does not grow.
#[test]
fn a_session_forgets_a_panicked_terminal_when_it_exits() {
    let (mut session, router_rx) = bare_session();
    let (bad, other) = (TerminalId::from(1), TerminalId::from(2));
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    session.show(vec![Shown {
        id: bad,
        state: state.clone(),
    }]);
    session.stop_reading(bad, "snapshot", &"boom");
    assert_eq!(session.panicked, vec![bad]);
    assert!(router_rx.try_recv().is_ok(), "reported");

    // An exit for a terminal the session never saw changes nothing.
    session.forget(other);
    assert_eq!(session.panicked, vec![bad]);

    session.forget(bad);
    assert!(session.panicked.is_empty(), "the exit pruned the list");
}

/// The exit arrives before the panic report: the terminal is no longer
/// shown or pending, so no later push can read it and report it again.
#[test]
fn an_exit_before_the_panic_report_leaves_nothing_to_read() {
    let (mut session, router_rx) = bare_session();
    let t = TerminalId::from(1);
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    session.show(vec![Shown { id: t, state }]);
    session.forget(t);
    assert!(session.visible.is_empty() && session.pending.is_empty());
    session
        .push_with(Duration::ZERO, &mut |_: TermGuard<'_>,
                                         _: TerminalId,
                                         _: (
            &mut bool,
            &mut Option<u64>,
            bool,
            &[Pos],
        ),
                                         _: u64,
                                         _: Instant,
                                         _: &mut Scratch|
         -> Option<TermUpdate> {
            panic!("read a terminal that exited")
        })
        .expect("push");
    assert_eq!(session.panicked, Vec::<TerminalId>::new());
    assert!(router_rx.try_recv().is_err(), "nothing reported");
}

#[test]
fn pending_views_coalesce_to_the_latest() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = listen_at(&path).expect("listen");
    let peer = connect_at(&path).expect("connect");
    set_read_timeout(&peer, Some(Duration::from_secs(5))).expect("timeout");
    let stream = SharedStream::new(accept(&listener).expect("accept"));

    // A client that is not reading: the router keeps queueing.
    let (outbox, inbox) = outbox(QueueBudget::default());
    for i in 0..100u64 {
        let mut v = witty_protocol::WorkspaceView::default();
        v.name = witty_protocol::WireChars::cut(format!("v{i}"));
        outbox.msg(ServerMsg::Workspace(v));
        let mut sv = witty_protocol::SessionView::default();
        sv.id = i.into();
        outbox.msg(ServerMsg::ClosedSessions([sv].into()));
    }
    outbox.msg(ServerMsg::notice("after"));
    assert_eq!(
        inbox.rx.len(),
        2,
        "one marker for the views, plus the notice"
    );
    outbox.close(ServerMsg::WindowClosed);

    let (_ctl_tx, ctl_rx) = bounded(1);
    let (wake_tx, wake_rx) = bounded(1);
    let session = Session::new(
        WindowId::from(1),
        stream,
        inbox,
        ctl_rx,
        wake_rx,
        Arc::new(ClientDamage::new(wake_tx)),
        Instant::now(),
        Arc::new(KeyStamps::new(false)),
        unbounded().0,
    );
    let runner = std::thread::spawn(move || session.run());
    let mut reader = FrameReader::new(&peer);
    let mut got = Vec::new();
    while let Ok(Some(m)) = reader.read_msg::<ServerMsg>() {
        got.push(m);
    }
    runner.join().expect("session");
    assert_eq!(got.len(), 4, "{got:?}");
    assert!(matches!(&got[0], ServerMsg::Workspace(v) if v.name == "v99"));
    assert!(matches!(&got[1], ServerMsg::ClosedSessions(l) if l[0].id.0 == 99));
    assert!(matches!(&got[2], ServerMsg::Notice { text } if text == "after"));
    assert!(matches!(got[3], ServerMsg::WindowClosed));
}

/// A window is sent messages as fast as it reads them while an op of it waits: once the terminal is free the op runs,
/// before the flood ends.
#[test]
fn a_flood_of_messages_does_not_keep_a_session_from_a_free_lock() {
    const FLOOD: usize = 8;
    let (ran_tx, ran) = crossbeam_channel::unbounded();
    let t = Terminal::with_hook(1, |_| {
        Box::new(move || ran_tx.send(()).expect("the test listens"))
    });
    // More than the socket holds: the session is writing one until the test reads it, and by then the next is queued.
    let long = ServerMsg::SelectedText {
        text: WireText::cut("x".repeat(1024 * 1024)),
    };
    let mut w = fixture().start();
    let guard = lock(&t.state);
    assert!(w.out.op(t.op(TermAct::Resize {
        cols: 30,
        rows: 8,
        cell_px: None
    })));
    w.reached();
    assert!(w.out.msg(long.clone()));
    assert!(w.out.msg(long.clone()));
    let first = w.read();
    // The session took the first in the op's wait, and the second follows it.
    drop(guard);
    let mut flood = Vec::new();
    for _ in 0..FLOOD {
        assert!(w.out.msg(long.clone()));
        flood.push(w.read());
    }
    let ran_in_the_flood = ran.try_recv().is_ok();
    flood.push(w.read());
    w.sync();

    assert!(ran_in_the_flood, "the op waited for the flood to end");
    assert_eq!(first, long);
    assert!(flood.iter().all(|m| *m == long));
    w.end();
}
