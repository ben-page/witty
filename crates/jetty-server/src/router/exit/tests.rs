#![allow(clippy::expect_used)]

use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::bounded;
use jetty_core::WindowId;
use jetty_protocol::AttachTo;

use super::*;
use crate::router::test_support::{self, LIVENESS, link};
use crate::router::{Moment, Turn, Wake};

/// A router of `test_support::config()` that waits `no_client` for a
/// first client.
fn router_waiting(no_client: Duration) -> Router {
    let mut cfg = test_support::config();
    cfg.exit_waits.no_client = no_client;
    test_support::router_of(cfg)
}

fn turn(r: &mut Router) -> Turn {
    let mut poll = Instant::now() + LIVENESS;
    r.turn(Wake::Timeout, Moment::read(), &mut None, &mut poll)
}

/// No client reached the server within its wait: its wait for a message
/// ends, and it exits.
#[test]
fn a_router_no_client_reached_exits_once_its_wait_is_over() {
    let r = router_waiting(Duration::ZERO);
    let (tx, rx) = bounded(1);
    thread::spawn(move || {
        let mut r = r;
        let woke = matches!(r.next(Instant::now() + LIVENESS * 2), Wake::Timeout);
        let _ = tx.send((woke, matches!(turn(&mut r), Turn::Exit)));
    });
    let (woke, exited) = rx.recv_timeout(LIVENESS).expect("the router's wait ended");
    assert!(woke, "woken by its timer");
    assert!(exited, "exited once nobody came");
}

/// Before its wait is over, a router no client reached keeps waiting.
#[test]
fn a_router_waits_for_its_first_client_until_its_wait_is_over() {
    let mut r = router_waiting(LIVENESS * 30);
    assert!(matches!(turn(&mut r), Turn::Continue));
}

/// A window that attached keeps the server, and so do the terminals it
/// leaves behind, though the wait for a first client is long over.
#[test]
fn a_client_that_came_keeps_the_server_after_the_wait() {
    let mut r = router_waiting(Duration::ZERO);
    let w = WindowId::from(1);
    let (link, _guard) = link(w, AttachTo::Default);
    r.attach(link);
    assert_eq!(r.connections.window_ids().len(), 1, "the window attached");
    assert!(
        r.no_client_until.is_some_and(|at| Instant::now() >= at),
        "the wait is over"
    );
    assert!(
        matches!(turn(&mut r), Turn::Continue),
        "kept with its window"
    );
    r.detach(w);
    assert!(!r.terminals.is_empty(), "its terminal stays");
    assert!(
        matches!(turn(&mut r), Turn::Continue),
        "kept with its terminal"
    );
}

/// A server holding terminals is kept after the wait, even with no
/// client counted (the model alone holds one here).
#[test]
fn terminals_keep_the_server_after_the_wait() {
    let mut r = router_waiting(Duration::ZERO);
    let _ = r.model.attach_window(WindowId::from(1)).expect("attach");
    assert!(!r.connections.had_client());
    assert!(matches!(turn(&mut r), Turn::Continue));
}

/// A store whose save says it started, then returns only once
/// `released` is closed.
struct HeldStore {
    entered: crossbeam_channel::Sender<()>,
    released: crossbeam_channel::Receiver<()>,
}

impl jetty_core::SessionStore for HeldStore {
    fn load(&self) -> Result<Vec<jetty_core::SessionRecord>, jetty_core::StoreError> {
        Ok(Vec::new())
    }
    fn save(&self, _items: &[jetty_core::SessionRecord]) -> Result<(), jetty_core::StoreError> {
        let _ = self.entered.send(());
        let _ = self.released.recv();
        Ok(())
    }
}

/// A router dropped before its exit path ran (a panic escaped it) stops
/// listening before it waits for the store's last save.
#[test]
fn a_dropped_router_stops_listening_before_it_waits_for_the_store() {
    let (entered_tx, entered) = bounded(1);
    let (release, released) = bounded::<()>(0);
    let mut cfg = test_support::config();
    cfg.store = Box::new(HeldStore {
        entered: entered_tx,
        released,
    });
    cfg.exit_waits.store = LIVENESS * 30;
    let mut r = test_support::router_of(cfg);
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("s.sock");
    let listener = jetty_platform::listen_at(&path).expect("listen");
    r.listening = Some(
        crate::listener::Listening::start(
            listener,
            crossbeam_channel::unbounded().0,
            Instant::now(),
            crate::QueueBudget::default(),
            Arc::new(crate::latency::KeyStamps::new(false)),
            jetty_platform::shutdown_listener,
            crate::HANDSHAKE_TIMEOUT,
        )
        .expect("listening"),
    );
    r.persist.save(Vec::new());
    entered.recv_timeout(LIVENESS).expect("the save started");

    let dropped = thread::spawn(move || drop(r));
    let deadline = Instant::now() + LIVENESS;
    let mut gone = !path.exists();
    while !gone && Instant::now() < deadline {
        // A polling interval, not a synchronisation point.
        thread::sleep(Duration::from_millis(10));
        gone = !path.exists();
    }
    // The store returns, so the drop ends whatever the order was.
    drop(release);
    let _ = dropped.join();
    assert!(
        gone,
        "still listening while the store's last save was awaited"
    );
}

thread_local! {
    /// The socket file a test watches, and whether it still existed at
    /// each window's close (see [`note_listening`]).
    static WATCHED: std::cell::RefCell<(Option<std::path::PathBuf>, Vec<bool>)> =
        const { std::cell::RefCell::new((None, Vec::new())) };
}

/// A watchdog seam that starts no watchdog and notes whether the watched
/// socket file still existed: it runs as each window is closed, on the
/// router's (here the test's) thread.
#[allow(clippy::unnecessary_wraps)] // the `SpawnThread` seam's signature
fn note_listening(_name: String, _f: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    WATCHED.with(|w| {
        let mut w = w.borrow_mut();
        let listening = w.0.as_ref().is_some_and(|p| p.exists());
        w.1.push(listening);
    });
    Ok(())
}

/// Quit All from a window, or from an empty window with another window
/// open: the router stops listening before it closes any window.
#[test]
fn quit_all_stops_listening_before_it_closes_any_window() {
    for from_empty in [false, true] {
        let mut r = test_support::router();
        r.connections.set_spawn_watchdog(note_listening);
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("s.sock");
        let listener = jetty_platform::listen_at(&path).expect("listen");
        r.listening = Some(
            crate::listener::Listening::start(
                listener,
                crossbeam_channel::unbounded().0,
                Instant::now(),
                crate::QueueBudget::default(),
                Arc::new(crate::latency::KeyStamps::new(false)),
                jetty_platform::shutdown_listener,
                crate::HANDSHAKE_TIMEOUT,
            )
            .expect("listening"),
        );
        WATCHED.with(|w| *w.borrow_mut() = (Some(path), Vec::new()));
        let (window, empty) = (WindowId::from(1), WindowId::from(2));
        let (link_w, _gw) = link(window, AttachTo::Default);
        r.attach(link_w);
        let (link_e, _ge) = link(empty, AttachTo::Overview);
        r.attach(link_e);
        let from = if from_empty { empty } else { window };

        let mut poll = Instant::now() + LIVENESS;
        let wake = Wake::Msg(crate::router::RouterMsg::FromClient(
            from,
            jetty_protocol::ClientMsg::QuitAll,
        ));
        let end = r.turn(wake, Moment::read(), &mut None, &mut poll);

        assert!(matches!(end, Turn::Exit), "from_empty {from_empty}");
        let seen = WATCHED.with(|w| w.borrow().1.clone());
        assert_eq!(
            seen,
            [false],
            "from_empty {from_empty}: closed one window, while listening?"
        );
    }
}

fn panicking_shutdown(_listener: &jetty_platform::Listener) -> io::Result<()> {
    panic!("injected: stopping the accept loop panicked")
}

/// Steps after the exit decision panic (stopping the listener, standing
/// in for the last save, which has no seam; and each terminal's kill):
/// the router still returns, reports the panic, and has told every
/// terminal to end.
#[test]
fn a_panic_after_the_exit_decision_still_kills_every_terminal() {
    // No client comes and the model holds nothing: the first turn exits.
    let mut r = router_waiting(Duration::ZERO);
    let mut kills = Vec::new();
    for t in 1..=2 {
        let (io, k) = test_support::kill_panicking();
        r.terminals.insert(jetty_core::TerminalId::from(t), io);
        kills.push(k);
    }
    let dir = tempfile::tempdir().expect("dir");
    let listening = crate::listener::Listening::start(
        jetty_platform::listen_at(&dir.path().join("s.sock")).expect("listen"),
        crossbeam_channel::unbounded().0,
        Instant::now(),
        crate::QueueBudget::default(),
        Arc::new(crate::latency::KeyStamps::new(false)),
        panicking_shutdown,
        crate::HANDSHAKE_TIMEOUT,
    )
    .expect("listening");

    let (tx, rx) = bounded(1);
    thread::spawn(move || {
        let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| r.run(listening)));
        let _ = tx.send(end.is_ok_and(|e| e == crate::router::RouterEnd::Panicked));
    });
    let reported = rx.recv_timeout(LIVENESS).expect("the router returned");

    let killed: Vec<usize> = kills
        .iter()
        .map(|k| k.load(std::sync::atomic::Ordering::SeqCst))
        .collect();
    assert_eq!(killed, [1, 1], "every terminal was told to end once");
    assert!(reported, "the router returned, reporting the panic");
}

/// A handshake that was welcomed and never sends `Attach` holds the
/// exit's wait open, and the inbox never empties: the router still goes
/// on once its wait is over.
#[test]
fn a_busy_inbox_does_not_hold_the_exit_past_its_wait() {
    let mut cfg = test_support::config();
    cfg.exit_waits.handshake = Duration::ZERO;
    let (mut r, inbox) = test_support::router_and_inbox(cfg);
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("s.sock");
    r.listening = Some(
        crate::listener::Listening::start(
            jetty_platform::listen_at(&path).expect("listen"),
            crossbeam_channel::unbounded().0,
            Instant::now(),
            crate::QueueBudget::default(),
            Arc::new(crate::latency::KeyStamps::new(false)),
            jetty_platform::shutdown_listener,
            // Its handshakes outlast the test.
            LIVENESS * 30,
        )
        .expect("listening"),
    );
    // Welcomed, and never sends `Attach`.
    let late = jetty_platform::connect_at(&path).expect("connect");
    jetty_protocol::write_msg(
        &mut &late,
        &jetty_protocol::ClientMsg::Hello {
            proto: jetty_protocol::PROTO_VERSION,
            client_version: "test".into(),
        },
    )
    .expect("send Hello");
    assert!(
        matches!(
            jetty_protocol::FrameReader::new(&late).read_msg::<ServerMsg>(),
            Ok(Some(ServerMsg::Welcome { .. }))
        ),
        "welcomed"
    );
    r.stop_listening();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let spam = thread::spawn({
        let stop = Arc::clone(&stop);
        move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = inbox.send(RouterMsg::ClientGone(WindowId::from(9)));
                thread::yield_now();
            }
        }
    });

    let (tx, rx) = bounded(1);
    thread::spawn(move || {
        r.close_welcomed();
        let _ = tx.send(());
    });
    let returned = rx.recv_timeout(Duration::from_secs(5)).is_ok();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = spam.join();
    assert!(returned, "a busy inbox held the router past its wait");
}

fn no_thread(_name: String, _f: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    Err(io::Error::other("injected: no thread"))
}

/// The watchdog cannot start: the connection is cut at once, so the
/// closing session (here stuck until its connection ends, as one
/// writing to a client that stopped reading is) still ends and the
/// router's wait for it is bounded.
#[test]
fn a_close_without_a_watchdog_cuts_the_connection() {
    let mut r = test_support::router();
    r.connections.set_spawn_watchdog(no_thread);
    let w = WindowId::from(1);
    let (link, _guard) = link(w, AttachTo::Default);

    r.connections.close(w, link, ServerMsg::WindowClosed);

    let closing = r.connections.take_closing();
    let (done_tx, done) = bounded(1);
    thread::spawn(move || {
        for h in closing {
            let _ = h.join();
        }
        let _ = done_tx.send(());
    });
    assert!(
        done.recv_timeout(LIVENESS).is_ok(),
        "the closing session never ended: the connection was not cut"
    );
}

/// Windows 1 (`Default`) and 2 (`Overview`) and a tray link (3), attached on a harness; what they were sent so far
/// is taken.
fn two_windows_and_a_tray() -> test_support::RouterHarness {
    let mut h = test_support::RouterHarness::new(test_support::config());
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Overview);
    h.attach(3, AttachTo::Tray { launch_token: None });
    for n in 1..=3 {
        let _ = h.sent(n);
    }
    h
}

/// How many `Exiting` `sent` holds.
fn exitings(sent: &[ServerMsg]) -> usize {
    sent.iter()
        .filter(|m| matches!(m, ServerMsg::Exiting))
        .count()
}

/// `sent` holds one `Exiting`, before its `WindowClosed`.
fn told_before_closed(sent: &[ServerMsg], what: &str) {
    assert_eq!(exitings(sent), 1, "{what}: one Exiting: {sent:?}");
    let told = sent.iter().position(|m| matches!(m, ServerMsg::Exiting));
    let closed = sent
        .iter()
        .position(|m| matches!(m, ServerMsg::WindowClosed));
    assert!(
        closed.is_some() && told < closed,
        "{what}: Exiting before WindowClosed: {sent:?}"
    );
}

/// Quit All: every window and empty window is told the server exits before any is closed, so a window closed next
/// opens none of its queued launches (#85); the tray helper is told nothing.
#[test]
fn the_exit_decision_tells_every_window_before_it_closes_any() {
    let mut h = two_windows_and_a_tray();
    let now = test_support::RouterHarness::at(1);
    h.from(1, jetty_protocol::ClientMsg::QuitAll, now);
    assert!(h.r.finish_exit(), "a clean exit");
    told_before_closed(&h.sent(1), "window 1");
    told_before_closed(&h.sent(2), "the empty window");
    assert_eq!(exitings(&h.sent(3)), 0, "the tray is not told");

    // The decision is told once: a second stop tells nothing more.
    let mut h = two_windows_and_a_tray();
    h.r.stop_listening();
    h.r.stop_listening();
    assert_eq!(exitings(&h.sent(1)), 1, "told once");
    assert_eq!(exitings(&h.sent(2)), 1, "told once");
    assert_eq!(exitings(&h.sent(3)), 0, "the tray is not told");

    // `SIGTERM` (a reboot, a logout, a restart) is an exit decision too.
    let mut h = two_windows_and_a_tray();
    assert!(matches!(h.r.stop_for_restart(), Turn::Exit));
    assert!(h.r.finish_exit(), "a clean exit");
    told_before_closed(&h.sent(1), "SIGTERM, window 1");
    told_before_closed(&h.sent(2), "SIGTERM, the empty window");
    assert_eq!(exitings(&h.sent(3)), 0, "SIGTERM: the tray is not told");

    an_ordinary_close_does_not_say_the_server_exits();
}

/// A panic no terminal is blamed for, with no keeper keeping the terminals, is an exit decision too: it tells every
/// window once before it closes any (#85).
#[test]
fn the_panic_exit_tells_every_window_before_it_closes_any() {
    let mut h = two_windows_and_a_tray();
    let first: Box<dyn std::any::Any + Send> = Box::new("the first panic");
    assert!(!h.r.after_panic(None, &*first), "the router ends");
    told_before_closed(&h.sent(1), "panic, window 1");
    // The empty window is not closed on this path (it is sent its last notices); it is told first.
    let sent = h.sent(2);
    assert_eq!(exitings(&sent), 1, "panic, the empty window: {sent:?}");
    assert!(
        matches!(sent[0], ServerMsg::Exiting),
        "told first: {sent:?}"
    );
    assert_eq!(exitings(&h.sent(3)), 0, "panic: the tray is not told");
}

/// A window closed while the server goes on (its last terminal closed, another window still shows a workspace with
/// a terminal) is closed with no `Exiting`.
fn an_ordinary_close_does_not_say_the_server_exits() {
    let mut h = test_support::RouterHarness::new(test_support::config());
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Default);
    let ws = |h: &test_support::RouterHarness, n| {
        h.r.connections
            .workspace_of(WindowId::from(n))
            .expect("a window")
    };
    let (one, two) = (ws(&h, 1), ws(&h, 2));
    assert_ne!(one, two, "each window shows its own workspace");
    let first = |h: &test_support::RouterHarness, w| {
        h.r.model.workspace(w).expect("a workspace").tabs[0]
            .layout
            .terminals()[0]
    };
    let (t, other) = (first(&h, one), first(&h, two));
    h.from(
        1,
        jetty_protocol::ClientMsg::CloseTerminal {
            term: t.get().into(),
        },
        test_support::RouterHarness::at(1),
    );
    let sent = h.sent(1);
    assert!(
        sent.iter().any(|m| matches!(m, ServerMsg::WindowClosed)),
        "window 1 is closed: {sent:?}"
    );
    assert_eq!(exitings(&sent), 0, "an ordinary close: {sent:?}");
    assert!(h.r.terminals.contains(other), "window 2's terminal runs");
    assert_eq!(exitings(&h.sent(2)), 0, "window 2 goes on");
}
