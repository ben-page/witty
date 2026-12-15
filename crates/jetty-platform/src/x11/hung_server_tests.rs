//! [`server_time`](super::server_time), [`click_token`](super::click_token) and the session's raise against X
//! servers of our own on a Unix socket, never a real display: one that never answers, one that answers the setup and
//! then never replies, one that answers the atoms and then stops reading, and one that is gone. Every call ends
//! within [`X_DEADLINE`] and a margin.

use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};

use super::bounded::Target;
use super::fake_server::{Answer, FakeServer, bounded, target};
use super::session::{X11Session, XDisplay};
use super::{Link, X_DEADLINE, click_token_at, server_time_at};
use crate::keys::NoKeyTap;
use crate::{ActivationToken, PlatformError};

#[test]
fn a_server_that_never_answers_times_out() {
    let server = FakeServer::start(Answer::Nothing);
    let target = server.target();
    let (result, took) = bounded(move || click_token_at(&target, "Jetty"));
    assert!(result.is_err(), "a token from a silent server: {result:?}");
    assert!(
        took >= X_DEADLINE,
        "gave up after {took:?}, before the deadline"
    );
    server.join();
}

#[test]
fn a_server_that_stalls_after_the_setup_times_out() {
    let server = FakeServer::start(Answer::SetupOnly);
    let target = server.target();
    let (result, took) = bounded(move || server_time_at(&target));
    let err = result.expect_err("a time from a stalled server");
    assert!(
        !matches!(
            &err,
            PlatformError::X11 {
                context: "connect",
                ..
            }
        ),
        "the setup was answered, so the stall is after it: {err}"
    );
    assert!(
        took >= X_DEADLINE,
        "gave up after {took:?}, before the deadline"
    );
    server.join();
}

#[test]
fn a_closed_socket_fails_at_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("x");
    drop(UnixListener::bind(&path).expect("bind"));
    let target = target(&path);
    let (result, took) = bounded(move || click_token_at(&target, "Jetty"));
    assert!(result.is_err(), "a token from a closed socket: {result:?}");
    assert!(took < X_DEADLINE / 2, "a refused connection took {took:?}");
}

#[test]
fn after_a_raise_times_out_the_next_fails_at_once() {
    let server = FakeServer::start(Answer::AtomsThenDeaf);
    let target = server.target();
    let (result, _) = bounded(move || {
        let link = Link::open(&target, None, Instant::now() + X_DEADLINE)?;
        // Fill the socket: the server reads no more, so the writes stop at a short deadline of their own.
        link.conn
            .stream()
            .bound(Instant::now() + Duration::from_millis(100));
        let data = vec![0u8; 32 * 1024];
        let filled = (0..1000).any(|_| {
            link.conn
                .change_property(
                    PropMode::APPEND,
                    link.window,
                    link.atoms._JETTY_SERVER_TIME,
                    AtomEnum::STRING,
                    8,
                    32 * 1024,
                    &data,
                )
                .map(drop)
                .and_then(|()| link.conn.flush())
                .is_err()
        });
        assert!(filled, "the socket never filled");
        let mut session = X11Session {
            link: Some(link),
            display: XDisplay {
                connection: None,
                screen: 0,
            },
            window: 0x0020_0001,
            no_keys: NoKeyTap,
        };
        let token = ActivationToken::new("test_TIME42").expect("a valid token");
        let first = session.raise(&token);
        let start = Instant::now();
        let second = session.raise(&token);
        Ok((first, second, start.elapsed(), session.link.is_none()))
    });
    let (first, second, took, dropped) = result.expect("the session opened");
    assert!(first.is_err(), "a raise on a full socket: {first:?}");
    assert!(dropped, "the session kept the timed-out connection");
    assert!(second.is_err(), "a raise after the timeout: {second:?}");
    assert!(took < X_DEADLINE / 2, "the second raise took {took:?}");
    server.join();
}

#[test]
fn a_tcp_display_on_a_closed_loopback_port_fails_at_once() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    let target = Target::tcp("localhost", port);
    let (result, took) = bounded(move || click_token_at(&target, "Jetty"));
    assert!(result.is_err(), "a token from a closed port: {result:?}");
    assert!(took < X_DEADLINE / 2, "a refused connection took {took:?}");
}
