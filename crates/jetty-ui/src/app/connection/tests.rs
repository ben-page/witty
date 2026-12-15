//! The window's connection lifecycle: what a failure says, and a connection cut before `Welcome`.

use std::sync::{Arc, Mutex};

use jetty_protocol::{AttachTo, PROTO_VERSION};

use super::super::test_support::connects_to;
use super::*;
use crate::banner::BannerAction;
use crate::conn::{ConnState, Connection, StopError};

const P: u32 = PROTO_VERSION;

#[test]
fn a_stop_failure_is_not_called_unreachable() {
    let text = failure_text(&UiError::StopServer(StopError::StillRunning));
    assert_eq!(
        text,
        "Could not stop the old Jetty server: the server is still running after SIGKILL."
    );
    let text = failure_text(&UiError::UntrustedPeer);
    assert_eq!(
        text,
        "Could not reach the Jetty server: the server socket belongs to another user."
    );
}

#[test]
fn a_start_failure_says_so_once() {
    let text = failure_text(&UiError::StartServer(std::io::Error::other(
        "another server uses the state folder (/s/jetty)",
    )));
    assert_eq!(
        text,
        "Could not start the Jetty server: another server uses the state folder (/s/jetty)."
    );
}

// A connection cut before `Welcome`.

/// A window whose connect answers each request with a connection the server cut with [`ConnState::ServerGone`],
/// after a `Welcome` when `welcomed`; the requests are recorded as [`connects_to`] does.
fn cut_connects(
    app: &mut ClientApp,
    welcomed: bool,
) -> Arc<Mutex<Vec<(AttachTo, crate::conn::ServerStart)>>> {
    connects_to(app, move || {
        let (conn, peer) = Connection::pair();
        if welcomed {
            peer.ready(P);
        }
        peer.end(ConnState::ServerGone);
        conn
    })
}

#[test]
fn a_connection_that_ends_before_welcome_is_tried_again_without_starting_a_server() {
    use crate::conn::ServerStart::{IfNoneAnswers, Never};
    let mut app = ClientApp::for_test_offline();
    let asked = cut_connects(&mut app, false);
    app.restart();
    app.await_connect();
    app.drain();
    app.await_connect();
    app.drain();
    assert_eq!(
        *asked.lock().unwrap(),
        [
            (AttachTo::Default, IfNoneAnswers),
            (AttachTo::Default, Never)
        ]
    );
    // The second cut shows the banner and asks for nothing more.
    assert_eq!(
        app.current_banner(),
        Some((
            "The Jetty server stopped.".to_owned(),
            BannerAction::Reconnect
        ))
    );
    assert_eq!(asked.lock().unwrap().len(), 2);
}

#[test]
fn a_connection_that_ends_after_welcome_is_not_tried_again() {
    let mut app = ClientApp::for_test_offline();
    let asked = cut_connects(&mut app, true);
    app.restart();
    app.await_connect();
    app.drain();
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert_eq!(
        app.current_banner(),
        Some((
            "The Jetty server stopped.".to_owned(),
            BannerAction::Reconnect
        ))
    );
}
