//! The session's reconnect after a failed raise or setup, against X servers of our own on a Unix socket, never a
//! real display. The backoff runs on the `now` each call is given; the I/O deadline on the real clock.

use std::time::{Duration, Instant};

use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle};

use super::bounded::Target;
use super::fake_server::{self, Answer, FakeServer, bounded, bounded_for};
use super::keys::{KEYS_DEADLINE, X11KeyTap};
use super::retry::{RETRY_FIRST, Retry, just_before};
use super::session::{X11Session, XDisplay};
use super::{Link, X_DEADLINE};
use crate::{ActivationToken, Activator as _, PlatformError};

/// `CreateWindow`'s opcode.
const CREATE_WINDOW: u8 = 1;

/// `SendEvent`'s opcode.
const SEND_EVENT: u8 = 25;

/// The display the test sessions adopt.
const DISPLAY: XDisplay = XDisplay {
    connection: None,
    screen: 0,
};

/// The window the test sessions raise.
const WINDOW: u32 = 0x0020_0001;

fn token() -> ActivationToken {
    ActivationToken::new("test_TIME42").expect("a valid token")
}

/// A session on `target` without a connection, a try due. Its key tap starts nothing: it is never pumped.
fn unconnected(target: Target) -> X11Session {
    X11Session {
        link: None,
        drop_query: None,
        keys: X11KeyTap::idle(target.clone(), WINDOW, KEYS_DEADLINE),
        target,
        screen: 0,
        retry: Retry::default(),
        display: DISPLAY,
        window: WINDOW,
    }
}

/// A session on `target` whose raise at `t0` just failed: its connection, to a server that answers the atoms and
/// then reads no more ([`Answer::AtomsThenDeaf`]), had a full socket.
fn after_a_failed_raise(target: Target, t0: Instant) -> Result<X11Session, PlatformError> {
    let link = Link::open(&target, Some(0), Instant::now() + X_DEADLINE)?;
    fake_server::fill(&link);
    let mut session = X11Session {
        link: Some(link),
        ..unconnected(target)
    };
    let raised = session.raise_at(&token(), t0);
    assert!(raised.is_err(), "a raise on a full socket: {raised:?}");
    assert!(
        session.link.is_none(),
        "the session kept the timed-out connection"
    );
    Ok(session)
}

/// Whether a raise at `now` failed, and how long it took.
fn raise_timed(session: &mut X11Session, now: Instant) -> (bool, Duration) {
    let start = Instant::now();
    let failed = session.raise_at(&token(), now).is_err();
    (failed, start.elapsed())
}

#[test]
fn a_raise_after_the_backoff_reconnects_and_raises() {
    let server = FakeServer::start_each(vec![
        Answer::AtomsThenDeaf,
        Answer::Compositing {
            atom: 0x123,
            owner: 0,
        },
        // A spare: a connection too many is counted.
        Answer::Nothing,
    ]);
    let target = server.target();
    let (result, _) = bounded(move || {
        let t0 = Instant::now();
        let mut session = after_a_failed_raise(target, t0)?;
        let ready_early = session.ready(just_before(t0 + RETRY_FIRST));
        let ready_due = session.ready(t0 + RETRY_FIRST);
        let raised = session.raise_at(&token(), t0 + RETRY_FIRST);
        Ok((ready_early, ready_due, raised, session.link.is_some()))
    });
    let (ready_early, ready_due, raised, linked) = result.expect("the session opened");
    assert!(!ready_early, "ready before the backoff");
    assert!(ready_due, "not ready once the backoff is due");
    assert!(raised.is_ok(), "the raise after the backoff: {raised:?}");
    assert!(linked, "no connection after the raise");
    let seen = server.join_seen();
    assert_eq!(seen.connections, 2, "connections");
    assert!(
        seen.opcodes.contains(&CREATE_WINDOW) && seen.opcodes.contains(&SEND_EVENT),
        "the reconnect made no window or sent no raise: {:?}",
        seen.opcodes
    );
}

#[test]
fn a_hung_server_costs_one_deadline_per_backoff_period() {
    let server = FakeServer::start_each(vec![
        Answer::AtomsThenDeaf,
        Answer::Nothing,
        Answer::Nothing,
        // A spare: a connection too many is counted.
        Answer::Nothing,
    ]);
    let target = server.target();
    // The failed raise and the two tries on the hung server: three deadlines.
    let (result, _) = bounded_for(3, move || {
        let t0 = Instant::now();
        let mut session = after_a_failed_raise(target, t0)?;
        let t1 = t0 + RETRY_FIRST;
        Ok([
            raise_timed(&mut session, t0 + Duration::from_millis(500)),
            raise_timed(&mut session, t1),
            raise_timed(&mut session, t1 + Duration::from_millis(1900)),
            raise_timed(&mut session, t1 + Duration::from_secs(2)),
        ])
    });
    let [early, first_try, between, second_try] = result.expect("the session opened");
    for (name, (failed, _)) in [
        ("before the backoff", early),
        ("the first try", first_try),
        ("between the tries", between),
        ("the second try", second_try),
    ] {
        assert!(failed, "{name} raised on a hung server");
    }
    assert!(
        early.1 < X_DEADLINE / 2,
        "a raise before the backoff took {:?}",
        early.1
    );
    assert!(
        first_try.1 >= X_DEADLINE,
        "the first try gave up after {:?}",
        first_try.1
    );
    assert!(
        between.1 < X_DEADLINE / 2,
        "a raise between the tries took {:?}",
        between.1
    );
    assert!(
        second_try.1 >= X_DEADLINE,
        "the second try gave up after {:?}",
        second_try.1
    );
    assert_eq!(server.join_seen().connections, 3, "connections");
}

#[test]
fn a_session_whose_setup_failed_reconnects_later() {
    let server = FakeServer::start_each(vec![
        Answer::Nothing,
        Answer::Compositing {
            atom: 0x123,
            owner: 0,
        },
        // A spare: a connection too many is counted.
        Answer::Nothing,
    ]);
    let target = server.target();
    let (result, _) = bounded(move || {
        let t0 = Instant::now();
        let start = Instant::now();
        let keys = X11KeyTap::idle(target.clone(), WINDOW, KEYS_DEADLINE);
        let mut session = X11Session::on(target, 0, DISPLAY, WINDOW, keys, t0);
        let took = start.elapsed();
        let linked = session.link.is_some();
        let ready = session.ready(t0);
        let raised = session.raise_at(&token(), t0 + RETRY_FIRST);
        Ok((took, linked, ready, raised))
    });
    let (took, linked, ready, raised) = result.expect("a session");
    assert!(took >= X_DEADLINE, "the setup gave up after {took:?}");
    assert!(!linked, "a connection from a silent server");
    assert!(!ready, "ready at once after a failed setup");
    assert!(raised.is_ok(), "the raise after the backoff: {raised:?}");
    assert_eq!(server.join_seen().connections, 2, "connections");
}

#[test]
fn a_reconnect_whose_raise_fails_keeps_the_backoff_doubling() {
    let server = FakeServer::start_each(vec![
        Answer::AtomsThenDeaf,
        Answer::AtomsThenRefuse,
        // A spare: a connection too many is counted.
        Answer::Nothing,
    ]);
    let target = server.target();
    let (result, _) = bounded(move || {
        let t0 = Instant::now();
        let mut session = after_a_failed_raise(target, t0)?;
        let t1 = t0 + RETRY_FIRST;
        let start = Instant::now();
        let refused = session.raise_at(&token(), t1);
        let took = start.elapsed();
        let wait = session.retry.wait();
        let linked = session.link.is_some();
        let early = raise_timed(&mut session, just_before(t1 + 2 * RETRY_FIRST));
        Ok((refused, took, wait, linked, early))
    });
    let (refused, took, wait, linked, early) = result.expect("the session opened");
    // The reconnect opened: the error is the raise's own, and it came at once, not at the deadline.
    assert!(
        matches!(
            &refused,
            Err(PlatformError::X11 {
                context: "_NET_ACTIVE_WINDOW" | "startup notification" | "flush",
                ..
            })
        ),
        "a raise on a connection that refuses it: {refused:?}"
    );
    assert!(took < X_DEADLINE / 2, "the refused raise took {took:?}");
    assert_eq!(wait, 2 * RETRY_FIRST, "the wait after the second failure");
    assert!(!linked, "the session kept the refusing connection");
    assert!(early.0, "a raise before the doubled backoff");
    assert!(
        early.1 < X_DEADLINE / 2,
        "a raise before the doubled backoff took {:?}",
        early.1
    );
    assert_eq!(server.join_seen().connections, 2, "connections");
}

/// A window on a display that is not X11: raw-window-handle makes an Xlib display handle only from a raw pointer
/// (`unsafe`).
struct Elsewhere;

impl HasDisplayHandle for Elsewhere {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

#[test]
fn a_raise_refused_before_any_io_spends_no_try() {
    let server = FakeServer::start(Answer::Compositing {
        atom: 0x123,
        owner: 0,
    });
    let target = server.target();
    let (result, _) = bounded(move || {
        let now = Instant::now();
        let mut session = unconnected(target);
        let timeless = ActivationToken::new("test").expect("a valid token");
        let untimed = session.raise_at(&timeless, now);
        let ready = session.ready(now);
        let wait = session.retry.wait();
        let elsewhere = session.activate(&Elsewhere, &token());
        Ok((untimed, ready, wait, elsewhere))
    });
    let (untimed, ready, wait, elsewhere) = result.expect("no I/O");
    assert!(untimed.is_err(), "a raise with a token without a time");
    assert!(ready, "not ready after a refused raise");
    assert_eq!(wait, Duration::ZERO, "a refused raise spent a try");
    assert!(elsewhere.is_err(), "a raise of a window on another display");
    assert_eq!(server.join_seen().connections, 0, "connections");
}

#[test]
#[allow(unsafe_code)]
fn the_session_activates_only_on_its_adopted_display() {
    use crate::WindowSession;
    use crate::conformance::{activator_conformance, window_session_conformance};
    use raw_window_handle::XlibDisplayHandle;

    use x11rb::protocol::xproto::DESTROY_WINDOW_REQUEST;
    let server = FakeServer::start(Answer::Compositing {
        atom: 0x123,
        owner: 0,
    });
    let target = server.target();
    // No key server. Its independent helper never contacts the actual display.
    let dir = tempfile::tempdir().unwrap();
    let absent = fake_server::target(&dir.path().join("absent"));
    let keys = X11KeyTap::idle(absent, WINDOW, KEYS_DEADLINE);
    let session = X11Session::on(target, 0, DISPLAY, WINDOW, keys, Instant::now());
    // SAFETY: this handle contains no borrowed pointer. Its screen belongs to the private server.
    let window = unsafe { DisplayHandle::borrow_raw(XlibDisplayHandle::new(None, 0).into()) };
    window_session_conformance(Box::new(session), &window, false, true, |s| {
        activator_conformance(s.activator().unwrap(), &window);
    });
    let seen = server.join_seen();
    assert_eq!(seen.activations, [(WINDOW, 42)]);
    assert!(
        seen.opcodes.contains(&DESTROY_WINDOW_REQUEST),
        "the session destroyed its own X window"
    );
}

#[test]
fn a_drop_over_a_stalled_server_never_uses_stale_hover_coordinates() {
    use crate::WindowSession;
    let server = FakeServer::start(Answer::AtomsThenDeaf);
    let target = server.target();
    let (result, _) = bounded(move || {
        let link = Link::open(&target, Some(0), Instant::now() + X_DEADLINE)?;
        let mut session = X11Session {
            link: Some(link),
            ..unconnected(target)
        };
        let (tx, rx) = std::sync::mpsc::channel();
        session.drop_position(Some((12., 13.)), 1., tx);
        assert!(session.drop_query.is_some());
        assert!(!session.ready(Instant::now()));
        assert!(matches!(
            rx.recv_timeout(X_DEADLINE),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));
        session.poll_drop();
        assert!(session.link.is_none());
        Ok(())
    });
    result.expect("the session opened");
    server.join();
}

#[test]
#[ignore = "needs a private Xvfb"]
fn drop_query_maps_current_window_pixels_to_points_and_returns_the_link() {
    use crate::WindowSession;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, WindowClass};

    let xvfb = super::xvfb::Xvfb::start();
    let target = Target::parse(Some(&xvfb.display)).expect("display parses");
    let (owner, screen) = x11rb::connect(Some(&xvfb.display)).expect("connect to private Xvfb");
    let root = owner.setup().roots[screen].root;
    let window = owner.generate_id().expect("window id");
    owner
        .create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            root,
            50,
            30,
            400,
            200,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new(),
        )
        .expect("create window")
        .check()
        .expect("window created");
    owner
        .map_window(window)
        .expect("map window")
        .check()
        .expect("window mapped");
    owner
        .warp_pointer(x11rb::NONE, window, 0, 0, 0, 0, 120, 80)
        .expect("move pointer")
        .check()
        .expect("pointer moved");

    let link =
        Link::open(&target, Some(screen), Instant::now() + X_DEADLINE).expect("raise session");
    let mut session = X11Session {
        link: Some(link),
        window,
        ..unconnected(target)
    };
    let (tx, rx) = std::sync::mpsc::channel();
    session.drop_position(Some((1., 1.)), 2., tx);
    let pos = rx.recv_timeout(X_DEADLINE).expect("current pointer");
    assert_eq!(pos, (60., 40.));
    session.poll_drop();
    assert!(session.link.is_some());
}
